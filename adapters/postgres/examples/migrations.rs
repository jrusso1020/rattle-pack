//! A consumer of the public database API. Use a fresh disposable database.
use pack_model::database::{Database, Session, TransactionError};
use pack_model::migration::MigrationError;
use pack_model::Migration;
use pack_postgres::Postgres;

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
    let changes = [create, author];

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

    // The first new version and the first statement of the next version
    // must both roll back when the final statement fails.
    let index = Migration::new(
        3,
        "by_title",
        "CREATE INDEX books_by_title ON public.books (title)",
    );
    let broken = Migration::new(
        4,
        "broken",
        "ALTER TABLE public.books ADD COLUMN partial_change integer;
        ALTER TABLE public.books ADD COLUMN title text",
    );
    assert!(matches!(
        db.migrate(&[create, author, index, broken]),
        Err(TransactionError::Operation(MigrationError::Install {
            version: 4,
            ..
        }))
    ));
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
        db.migrate(&[edited, author]),
        Err(TransactionError::Operation(MigrationError::Diverged {
            version: 1
        }))
    ));
    assert_eq!(db.migrate(&[create, author, index]).unwrap().current(), 3);
    println!("Failed batch left neither schema changes nor versions. Drift rejected. Recovery reached version 3.");
}
