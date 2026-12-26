use pack_db::{Database, Migration, SavepointError, SavepointSession, Session};
use pack_sqlite::{Sqlite, SqliteSchema};
#[test]
fn migrations_are_atomic_and_savepoints_recover() {
    let path =
        std::env::temp_dir().join(format!("pack-adapter-contract-{}.db", std::process::id()));
    let db = Sqlite::open(path.to_str().unwrap()).unwrap();
    let first = Migration::schema(
        1,
        "schema",
        SqliteSchema,
        &[pack_db::schema::Change::CreateTable(
            pack_db::schema::Table::new("sample").add("id", pack_db::schema::Kind::Identity),
        )],
    )
    .unwrap();
    db.migrate(std::slice::from_ref(&first)).unwrap();
    assert_eq!(
        db.migrate(std::slice::from_ref(&first))
            .unwrap()
            .applied()
            .len(),
        0
    );
    assert!(db
        .migration_status(&[Migration::new(1, "drift", "SELECT 1")])
        .is_err());
    let failure = Migration::new(
        2,
        "failure",
        "CREATE TABLE public.must_rollback(id INTEGER); INSERT INTO public.absent VALUES(1)",
    );
    assert!(db.migrate(&[first.clone(), failure]).is_err());
    assert_eq!(db.migration_status(&[first]).unwrap().current(), 1);
    let mut tx = db.begin().unwrap();
    assert!(tx
        .query("SELECT * FROM public.must_rollback", &[], 1)
        .is_err());
    let result = tx.savepoint(|inner| {
        inner
            .query("INSERT INTO public.sample VALUES(1)", &[], 0)
            .unwrap();
        Err::<(), _>("undo")
    });
    assert!(matches!(result, Err(SavepointError::Operation("undo"))));
    assert!(tx
        .query("SELECT id FROM public.sample", &[], 1)
        .unwrap()
        .is_empty());
    tx.query("INSERT INTO public.sample VALUES(2)", &[], 0)
        .unwrap();
    tx.commit().unwrap();
    drop(db);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn migration_cannot_escape_its_transaction() {
    let path = std::env::temp_dir().join(format!(
        "pack-migration-authorizer-{}.db",
        std::process::id()
    ));
    let db = Sqlite::open(path.to_str().unwrap()).unwrap();
    for control in [
        "/* mixed case */ cOmMiT",
        "END",
        "ROLLBACK",
        "SAVEPOINT escape",
        "PRAGMA writable_schema=ON",
        "ATTACH ':memory:' AS escape",
    ] {
        let script = format!("CREATE TABLE public.partial(id INTEGER); {control}");
        let migration = Migration::new(1, "blocked", Box::leak(script.into_boxed_str()));
        assert!(db.migrate(&[migration]).is_err(), "{control}");
        let mut tx = db.begin().unwrap();
        assert!(tx.query("SELECT * FROM public.partial", &[], 1).is_err());
        tx.rollback().unwrap();
    }
    let good = Migration::new(1, "recovered", "CREATE TABLE public.recovered(id INTEGER)");
    assert_eq!(db.migrate(&[good]).unwrap().current(), 1);
    drop(db);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn printable_schema_rejects_embedded_nul() {
    use pack_db::schema::{Change, Table, Text};
    let path = std::env::temp_dir().join(format!("pack-printable-{}.db", std::process::id()));
    let db = Sqlite::open(path.to_str().unwrap()).unwrap();
    let migration = Migration::schema(
        1,
        "printable",
        SqliteSchema,
        &[Change::CreateTable(
            Table::new("printable").add("body", Text::new().printable(32)),
        )],
    )
    .unwrap();
    db.migrate(&[migration]).unwrap();
    db.transaction(|tx| tx.query("INSERT INTO public.printable VALUES('valid')", &[], 0))
        .unwrap();
    assert!(db
        .transaction(|tx| tx.query(
            "INSERT INTO public.printable VALUES('a' || char(0) || 'b')",
            &[],
            0
        ))
        .is_err());
    drop(db);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn session_sql_cannot_commit_the_owning_scope() {
    let path =
        std::env::temp_dir().join(format!("pack-session-authorizer-{}.db", std::process::id()));
    let db = Sqlite::open(path.to_str().unwrap()).unwrap();
    let result = db.transaction(|tx| {
        tx.query("CREATE TABLE public.atomic(id INTEGER)", &[], 0)?;
        assert!(tx.query("/* escape */ COMMIT", &[], 0).is_err());
        Err::<(), _>(String::from("synthetic operation failure"))
    });
    assert!(result.is_err());
    let mut tx = db.begin().unwrap();
    assert!(tx.query("SELECT * FROM public.atomic", &[], 1).is_err());
    tx.rollback().unwrap();
    drop(db);
    std::fs::remove_file(path).unwrap();
}
