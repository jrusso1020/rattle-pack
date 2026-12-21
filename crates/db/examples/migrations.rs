//! A consumer of the public database API. Use a fresh disposable database.
use pack_db::migration::MigrationError;
use pack_db::postgres::Error;
use pack_db::schema::{Change, Column, Kind, Text as SqlText};
use pack_db::{
    model, Database, Id, LikePattern, Migration, PageLimit, Postgres, PostgresSchema, Text,
    TransactionError, WriteError,
};

model! {
    pub struct Original("books") {
        pub id: Id,
        pub title: Text(128),
    }
}

model! {
    pub struct Book("books") {
        pub id: Id,
        pub title: Text(128),
        pub author: Option<Text>(64),
    }
}

fn exercise_writes(db: &Postgres<'_>, title: &Text) {
    let first = Id::new(1).unwrap();
    let second = Id::new(2).unwrap();
    let insert = Book::insert()
        .unwrap()
        .set(Book::id().unwrap(), &second)
        .unwrap()
        .set(Book::title().unwrap(), title)
        .unwrap()
        .set_null(Book::author().unwrap())
        .unwrap();
    let saved = db.insert(insert).unwrap().unwrap();
    assert!(saved.author.is_none());
    let unchanged = saved
        .edit(Book::id().unwrap())
        .unwrap()
        .set(Book::title().unwrap(), title)
        .unwrap()
        .set_null(Book::author().unwrap())
        .unwrap();
    assert!(unchanged.into_update().is_none());

    let author = Text::parse(b"Ada's name; $2", 64).unwrap();
    let edit = saved
        .edit(Book::id().unwrap())
        .unwrap()
        .set(Book::title().unwrap(), title)
        .unwrap()
        .set(Book::author().unwrap(), &author)
        .unwrap();
    assert!(!edit.changed(&Book::title().unwrap()));
    assert!(edit.changed(&Book::author().unwrap()));
    let update = edit.into_update().unwrap();
    assert_eq!(db.update(update).unwrap().unwrap().author, Some(author));

    // The scope is deliberately non-unique. Neither edit may survive.
    let broad = Book::update(Book::title().unwrap(), title)
        .unwrap()
        .set_null(Book::author().unwrap())
        .unwrap();
    assert!(matches!(
        db.update(broad),
        Err(TransactionError::Rollback {
            operation: WriteError::Adapter(Error::TooManyRows),
            ..
        })
    ));
    let mut credited = Book::select(PageLimit::new(2).unwrap()).unwrap();
    credited.is_not_null(&Book::author().unwrap()).unwrap();
    assert_eq!(db.all(credited).unwrap().len(), 2);
    // Both books have the title "Ada's book". Only the explicit pattern
    // treats _ as a single character and % as a sequence.
    for (pattern, expected) in [("A_a%", 2), ("a_a%", 0)] {
        let term = Text::parse(pattern.as_bytes(), 128).unwrap();
        let mut books = Book::select(PageLimit::new(2).unwrap()).unwrap();
        books
            .like(&Book::title().unwrap(), LikePattern::Wildcards(&term))
            .unwrap();
        assert_eq!(db.all(books).unwrap().len(), expected);
    }
    let clear = Book::update(Book::id().unwrap(), &first)
        .unwrap()
        .set_null(Book::author().unwrap())
        .unwrap();
    assert!(db.update(clear).unwrap().unwrap().author.is_none());
    // NOT (author = ...) still excludes NULL. Include anonymous books explicitly.
    let author = Book::author().unwrap();
    let different = author.eq(&Text::parse(b"Unknown", 64).unwrap()).negate();
    let mut named = Book::select(PageLimit::new(2).unwrap()).unwrap();
    named.filter(different.clone()).unwrap();
    assert_eq!(db.optional(named).unwrap().unwrap().id, second);
    let mut either = Book::select(PageLimit::new(2).unwrap()).unwrap();
    either
        .filter(different.or(author.is_null()).unwrap())
        .unwrap();
    assert_eq!(db.all(either).unwrap().len(), 2);
    let mut anonymous = Book::select(PageLimit::new(2).unwrap()).unwrap();
    anonymous.is_null(&Book::author().unwrap()).unwrap();
    assert_eq!(db.optional(anonymous).unwrap().unwrap().id, first);
    println!(
        "Bound edits and explicit NULL passed. Too many returned rows aborted the transaction."
    );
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
    let title = Text::parse(b"Ada's book", 128).unwrap();
    let insert = Original::insert()
        .unwrap()
        .set(Original::id().unwrap(), &Id::new(1).unwrap())
        .unwrap()
        .set(Original::title().unwrap(), &title)
        .unwrap();
    assert_eq!(db.insert(insert).unwrap().unwrap().title, title);
    let upgrade = db.migrate(&changes).unwrap();
    assert_eq!(upgrade.applied().len(), 1);
    let rows = db
        .select(
            "SELECT title, author FROM public.books WHERE id = 1",
            &[],
            1,
        )
        .unwrap();
    assert!(rows[0][0].as_deref() == Some(b"Ada's book".as_slice()));
    assert!(rows[0][1].as_deref() == Some(b"Unknown; anonymous".as_slice()));
    assert_eq!(db.migrate(&changes).unwrap().applied().len(), 0);
    println!("Preserved the original book through version 2. Repeat applied zero changes.");

    exercise_writes(&db, &title);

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
                Column::new("partial_change", Kind::Boolean(Some(false))),
            ),
            Change::AddColumn("books", Column::new("title", SqlText::new()).nullable()),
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
