#[path = "../../../examples/portable-db/src/bulk_insert.rs"]
mod bulk_insert;
use pack_db::{model, BuildError, BulkSession, Database, Dialect, Id, Insert, Session, WriteError};
model! { struct Alternate("missing_bulk_schema", "rows") { id:Id } }
model! { struct DefaultRow("portable_bulk_rows") { id:Id } }
#[test]
fn bulk_child() {
    let Ok(mode) = std::env::var("BULK_TEST_MODE") else {
        return;
    };
    let path = std::env::var("BULK_TEST_PATH").unwrap();
    let db = pack_sqlite::Sqlite::open(path).unwrap();
    if mode == "create" {
        bulk_insert::check(&db).unwrap()
    } else {
        assert_eq!(mode, "verify");
        bulk_insert::verify(&db).unwrap()
    }
}
#[test]
fn bulk_create_separate_reopen() {
    let path = std::env::temp_dir().join(format!(
        "pack-bulk-{}-{}.db",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    {
        let c = pack_sqlite::Connection::open(path.to_str().unwrap()).unwrap();
        c.execute("CREATE TABLE portable_bulk_rows(id INTEGER PRIMARY KEY,value BIGINT NOT NULL,optional BIGINT NULL)").unwrap();
    }
    for mode in ["create", "verify"] {
        assert!(std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "bulk_child", "--nocapture"])
            .env("BULK_TEST_MODE", mode)
            .env("BULK_TEST_PATH", &path)
            .status()
            .unwrap()
            .success());
    }
    let c = pack_sqlite::Connection::open(path.to_str().unwrap()).unwrap();
    let rows = c
        .query(
            "SELECT COUNT(*),MIN(id),MAX(id) FROM portable_bulk_rows",
            &[],
            1,
        )
        .unwrap();
    assert_eq!(
        rows,
        vec![vec![
            Some(b"17".to_vec()),
            Some(b"1".to_vec()),
            Some(b"17".to_vec())
        ]]
    );
    drop(c);
    std::fs::remove_file(path).unwrap();
}
#[test]
fn unsupported_and_empty_batches_do_not_connect() {
    let path = std::env::temp_dir().join(format!("pack-bulk-noio-{}.db", std::process::id()));
    let db = pack_sqlite::Sqlite::open(path.to_str().unwrap()).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(db.insert_all::<DefaultRow>(Vec::new()).unwrap(), 0);
    assert!(db
        .insert_all(vec![DefaultRow::insert()
            .unwrap()
            .default_values()
            .unwrap()])
        .is_err());
    assert!(db
        .insert_all(vec![DefaultRow::insert()
            .unwrap()
            .set(DefaultRow::id().unwrap(), &Id::new(1).unwrap())
            .unwrap()
            .on_conflict_do_nothing(DefaultRow::id().unwrap())
            .unwrap()])
        .is_err());
    let alternate = Alternate::insert()
        .unwrap()
        .set(Alternate::id().unwrap(), &Id::new(1).unwrap())
        .unwrap();
    assert!(db.insert_all(vec![alternate]).is_err());
    assert!(!path.exists());
    let row = DefaultRow::insert()
        .unwrap()
        .set(DefaultRow::id().unwrap(), &Id::new(1).unwrap())
        .unwrap();
    let preview = Insert::batch(vec![row]).unwrap();
    assert!(preview[0].supports_dialect(Dialect::Postgres));
    assert!(preview[0].supports_dialect(Dialect::Sqlite));
    assert!(!preview[0].supports_dialect(Dialect::Mysql));
}

#[test]
fn unsupported_scoped_bulk_mutations_are_clean_build_errors() {
    let path =
        std::env::temp_dir().join(format!("pack-bulk-unsupported-{}.db", std::process::id()));
    let db = pack_sqlite::Sqlite::open(path.to_str().unwrap()).unwrap();
    let mut tx = db.begin().unwrap();
    let delete = DefaultRow::delete(DefaultRow::id().unwrap(), &Id::new(1).unwrap()).unwrap();
    assert!(matches!(
        tx.delete_all(delete),
        Err(WriteError::Build(BuildError::UnsupportedDialect))
    ));
    let update = DefaultRow::update(DefaultRow::id().unwrap(), &Id::new(1).unwrap())
        .unwrap()
        .set(DefaultRow::id().unwrap(), &Id::new(1).unwrap())
        .unwrap();
    assert!(matches!(
        tx.update_all(update),
        Err(WriteError::Build(BuildError::UnsupportedDialect))
    ));
    tx.rollback().unwrap();
    std::fs::remove_file(path).unwrap();
}
