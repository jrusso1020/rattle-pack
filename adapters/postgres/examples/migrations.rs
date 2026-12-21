//! A consumer of the public database API. Use a fresh disposable database.
use pack_model::database::{Database, Session, TransactionError};
use pack_model::migration::MigrationError;
use pack_model::schema::{Change, Column as SchemaColumn, Kind, Text as SchemaText};
use pack_model::{Column, Id, Migration, Model, PageLimit, Row, RowError, Select, Table, Text};
use pack_postgres::Postgres;
use pack_postgres::PostgresSchema;

struct Book {
    id: Id,
    title: Text,
    author: Option<Vec<u8>>,
}

impl Model for Book {
    fn from_row(fields: &[Option<Vec<u8>>]) -> Result<Self, RowError> {
        let row = Row::new(fields, 3)?;
        Ok(Self {
            id: row.id(0)?,
            title: row.text(1, 64)?,
            author: row.optional(2)?.map(|bytes| bytes.to_vec()),
        })
    }
}

fn check_authors(db: &Postgres<'_>) {
    let mut tx = db.begin().unwrap();
    tx.query(
        "INSERT INTO public.books VALUES (2, $1, NULL)",
        &[b"Anonymous"],
        0,
    )
    .unwrap();
    let books = || {
        Select::<Book>::new(
            Table::new("public", "books", &["id", "title", "author"]).unwrap(),
            PageLimit::new(2).unwrap(),
        )
    };
    let author = Column::<Book, Text>::new("author").unwrap();
    let mut credited = books();
    credited.is_not_null(&author).unwrap();
    let rows = tx.all(credited).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id.get(), 1);
    assert_eq!(rows[0].title.as_bytes(), b"Ada's book");
    assert_eq!(
        rows[0].author.as_deref(),
        Some(b"Unknown; anonymous".as_slice())
    );

    let mut anonymous = books();
    anonymous.is_null(&author).unwrap();
    let rows = tx.all(anonymous).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id.get(), 2);
    assert!(rows[0].author.is_none());
    tx.rollback().unwrap();
}

fn main() {
    let db = Postgres::new(5432, "pack", "postgres").unwrap();
    let create = Migration::new(
        1,
        "create_books",
        "CREATE TABLE public.books (id integer PRIMARY KEY, title text NOT NULL)",
    );
    let author = Migration::new(
        2,
        "add_author",
        "ALTER TABLE public.books ADD COLUMN author text DEFAULT 'Unknown; anonymous'",
    );
    let mut changes = vec![create, author];

    // The test harness also exercises two installers racing on a fresh database.
    let status = db.migration_status(&changes).unwrap();
    let mode = std::env::args().nth(1);
    if mode.as_deref() == Some("--status") {
        println!(
            "Current {}, pending {}",
            status.current(),
            status.pending().len()
        );
        return;
    }
    let install = db.migrate_to(&changes, 1).unwrap();
    if mode.as_deref() == Some("--install") {
        println!("Installed {}", install.applied().len());
        return;
    }
    assert_eq!(install.pending().len(), 1);
    db.transaction(|tx| {
        tx.query(
            "INSERT INTO public.books VALUES (1, $1)",
            &[b"Ada's book"],
            0,
        )
    })
    .unwrap();
    let upgrade = db.migrate(&changes).unwrap();
    assert_eq!(upgrade.applied().len(), 1);
    check_authors(&db);
    assert_eq!(db.migrate(&changes).unwrap().applied().len(), 0);
    println!("Preserved the original book through version 2. Repeat applied zero changes.");

    // The first new version and the first statement of the next version
    // must both roll back when the final statement fails.
    let index = Migration::new(
        3,
        "by_title",
        "CREATE INDEX books_by_title ON public.books (title)",
    );
    // Keep installed SQL byte-for-byte. New versions can use typed changes.
    // Only the live catalog knows that version 1 already added title.
    let broken = Migration::schema(
        4,
        "broken",
        PostgresSchema,
        &[
            Change::AddColumn(
                "books",
                SchemaColumn::new("partial_change", Kind::Boolean(Some(false))),
            ),
            Change::AddColumn(
                "books",
                SchemaColumn::new("title", SchemaText::new()).nullable(),
            ),
        ],
    )
    .unwrap();
    changes.push(index);
    changes.push(broken);
    assert!(matches!(
        db.migrate(&changes),
        Err(TransactionError::Operation(MigrationError::Install {
            version: 4,
            ..
        }))
    ));
    changes.pop();
    assert_eq!(db.migration_status(&changes).unwrap().current(), 2);
    let intact = db
        .select(
            "SELECT 1 FROM public.books WHERE id = 1
        AND to_regclass('public.books_by_title') IS NULL
        AND NOT EXISTS (SELECT FROM information_schema.columns
          WHERE table_schema='public' AND table_name='books' AND column_name='partial_change')",
            &[],
            1,
        )
        .unwrap();
    assert_eq!(intact.len(), 1);
    let edited = Migration::new(1, "create_books", "SELECT 1");
    assert!(matches!(
        db.migrate(&[edited, changes[1].clone()]),
        Err(TransactionError::Operation(MigrationError::Diverged {
            version: 1
        }))
    ));
    assert_eq!(db.migrate(&changes).unwrap().current(), 3);
    println!("Failed batch left neither schema changes nor versions. Drift rejected. Recovery reached version 3.");
}
