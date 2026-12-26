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

#[test]
fn implicit_engine_rollback_cannot_autocommit_later_session_writes() {
    use pack_db::{model, Id, TransactionError, WriteSession};
    model! { pub struct Item("items") { pub id: Id } }
    let path =
        std::env::temp_dir().join(format!("pack-implicit-rollback-{}.db", std::process::id()));
    let db = Sqlite::open(path.to_str().unwrap()).unwrap();
    db.transaction(|tx| tx.query("CREATE TABLE public.items(id INTEGER PRIMARY KEY)", &[], 0))
        .unwrap();
    db.transaction(|tx| tx.query("INSERT INTO public.items VALUES(1)", &[], 0))
        .unwrap();
    let result = db.transaction(|tx| {
        let original = tx
            .query("INSERT OR ROLLBACK INTO public.items VALUES(1)", &[], 0)
            .unwrap_err();
        assert_eq!(original, "SQLite operation rejected");
        assert!(tx
            .query("INSERT INTO public.items VALUES(2)", &[], 0)
            .is_err());
        assert!(tx
            .insert(
                Item::insert()
                    .unwrap()
                    .set(Item::id().unwrap(), &Id::new(3).unwrap())
                    .unwrap()
            )
            .is_err());
        Err::<(), _>(original)
    });
    assert!(
        matches!(result, Err(TransactionError::Operation(error)) if error == "SQLite operation rejected")
    );
    let mut tx = db.begin().unwrap();
    let savepoint = tx.savepoint(|inner| {
        let error = inner
            .query("INSERT OR ROLLBACK INTO public.items VALUES(1)", &[], 0)
            .unwrap_err();
        Err::<(), _>(error)
    });
    assert!(
        matches!(savepoint, Err(SavepointError::Rollback { operation, .. }) if operation == "SQLite operation rejected")
    );
    assert!(tx
        .query("INSERT INTO public.items VALUES(4)", &[], 0)
        .is_err());
    assert!(tx.commit().is_err());
    assert_eq!(
        db.select("SELECT id FROM public.items", &[], 10).unwrap(),
        vec![vec![Some(b"1".to_vec())]]
    );
    db.transaction(|tx| tx.query("INSERT INTO public.items VALUES(2)", &[], 0))
        .unwrap();
    drop(db);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn caught_savepoint_panic_poisons_commit_and_rolls_back_outer_work() {
    let path = std::env::temp_dir().join(format!("pack-savepoint-panic-{}.db", std::process::id()));
    let db = Sqlite::open(path.to_str().unwrap()).unwrap();
    db.transaction(|tx| tx.query("CREATE TABLE public.items(id INTEGER)", &[], 0))
        .unwrap();
    let mut tx = db.begin().unwrap();
    tx.query("INSERT INTO public.items VALUES(1)", &[], 0)
        .unwrap();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _: Result<(), SavepointError<(), String>> = tx.savepoint(|inner| {
            inner
                .query("INSERT INTO public.items VALUES(2)", &[], 0)
                .unwrap();
            panic!("synthetic callback panic");
        });
    }));
    assert!(caught.is_err());
    assert!(tx
        .query("INSERT INTO public.items VALUES(3)", &[], 0)
        .is_err());
    assert!(tx.commit().is_err());
    assert!(db
        .select("SELECT id FROM public.items", &[], 10)
        .unwrap()
        .is_empty());
    drop(db);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn moved_session_cannot_commit_inside_its_savepoint_callback() {
    let first = std::env::temp_dir().join(format!("pack-scope-first-{}.db", std::process::id()));
    let second = std::env::temp_dir().join(format!("pack-scope-second-{}.db", std::process::id()));
    let db = Sqlite::open(first.to_str().unwrap()).unwrap();
    let other = Sqlite::open(second.to_str().unwrap()).unwrap();
    db.transaction(|tx| tx.query("CREATE TABLE public.items(id INTEGER)", &[], 0))
        .unwrap();
    let mut tx = db.begin().unwrap();
    let mut replacement = other.begin().unwrap();
    let result = tx.savepoint(|inner| {
        inner
            .query("INSERT INTO public.items VALUES(1)", &[], 0)
            .unwrap();
        std::mem::swap(inner, &mut replacement);
        assert!(replacement.commit().is_err());
        Ok::<_, ()>(())
    });
    assert!(matches!(result, Err(SavepointError::Release { .. })));
    assert!(tx.commit().is_err());
    assert!(db
        .select("SELECT id FROM public.items", &[], 10)
        .unwrap()
        .is_empty());
    drop(db);
    drop(other);
    std::fs::remove_file(first).unwrap();
    std::fs::remove_file(second).unwrap();
}

#[test]
fn rejected_multirow_typed_write_cannot_be_committed() {
    use pack_db::{model, Id, WriteSession};
    model! { pub struct Item("items") { pub id: Id, pub changed: bool } }
    let path = std::env::temp_dir().join(format!("pack-write-rowcap-{}.db", std::process::id()));
    let db = Sqlite::open(path.to_str().unwrap()).unwrap();
    // A malformed consumer schema deliberately lacks the model's unique key.
    db.transaction(|tx| {
        tx.query(
            "CREATE TABLE public.items(id INTEGER, changed INTEGER)",
            &[],
            0,
        )?;
        tx.query("INSERT INTO public.items VALUES(1,0),(1,0)", &[], 0)
    })
    .unwrap();
    let mut tx = db.begin().unwrap();
    let change = Item::update(Item::id().unwrap(), &Id::new(1).unwrap())
        .unwrap()
        .set(Item::changed().unwrap(), &true)
        .unwrap();
    assert!(tx.update(change).is_err());
    assert!(tx
        .query("INSERT INTO public.items VALUES(2,1)", &[], 0)
        .is_err());
    assert!(tx.commit().is_err());
    assert_eq!(
        db.select("SELECT changed FROM public.items", &[], 2)
            .unwrap(),
        vec![vec![Some(b"0".to_vec())], vec![Some(b"0".to_vec())]]
    );
    db.transaction(|tx| {
        tx.query("CREATE TABLE public.payload(body TEXT)", &[], 0)?;
        tx.query("INSERT INTO public.payload VALUES('original')", &[], 0)
    })
    .unwrap();
    let mut tx = db.begin().unwrap();
    assert_eq!(
        tx.query(
            "UPDATE public.payload SET body=hex(zeroblob(600000)) RETURNING body",
            &[],
            1
        )
        .unwrap_err(),
        "result byte cap"
    );
    assert!(tx
        .query("UPDATE public.payload SET body='later'", &[], 0)
        .is_err());
    assert!(tx.commit().is_err());
    assert_eq!(
        db.select("SELECT body FROM public.payload", &[], 1)
            .unwrap(),
        vec![vec![Some(b"original".to_vec())]]
    );
    db.transaction(|tx| tx.query("UPDATE public.payload SET body='recovered'", &[], 0))
        .unwrap();
    drop(db);
    std::fs::remove_file(path).unwrap();
}
