mod boundary;
mod adapter;
mod driver;
use pack_db::{model, Database, Id, Migration, WriteSession};
model! { pub struct Note("noteslite") { pub id: Id, pub done: bool, #[lock_version] pub version: Id } }
model! { pub struct Revision("noteslite_revision") { pub id: Id, pub note: Id } }
fn fail(e: impl std::fmt::Debug) -> String {
    format!("{e:?}")
}
// This exact function/model is compiled once and monomorphized for both drivers.
fn exercise<D: Database>(db: &D) -> Result<(), String>
where
    D::Tx: WriteSession,
    D::Error: std::fmt::Debug,
{
    let id = Id::new(1).unwrap();
    let row = db
        .insert(
            Note::insert()
                .map_err(fail)?
                .set(Note::id().map_err(fail)?, &id)
                .map_err(fail)?
                .set(Note::done().map_err(fail)?, &false)
                .map_err(fail)?,
        )
        .map_err(fail)?
        .ok_or("insert missing")?;
    assert_eq!(row.id, id);
    let row = db
        .update(
            Note::update(Note::id().map_err(fail)?, &id)
                .map_err(fail)?
                .expect_version(Id::new(1).unwrap()).map_err(fail)?
                .set(Note::done().map_err(fail)?, &true)
                .map_err(fail)?,
        )
        .map_err(fail)?
        .ok_or("update missing")?;
    assert!(row.done);
    let stale = Note::update(Note::id().map_err(fail)?, &id).map_err(fail)?
        .expect_version(Id::new(1).unwrap()).map_err(fail)?
        .set(Note::done().map_err(fail)?, &false).map_err(fail)?;
    assert!(matches!(db.transaction(|tx| tx.update_checked(stale).map_err(fail)), Ok(pack_db::WriteOutcome::Conflict)));
    let rows = db
        .all(Note::select(pack_db::PageLimit::new(10).unwrap()).map_err(fail)?)
        .map_err(fail)?;
    assert_eq!(rows.len(), 1);
    assert!(rows[0].done);
    let result = db.transaction(|tx| {
        let child = tx.insert(Revision::insert().map_err(fail)?
            .set(Revision::id().map_err(fail)?, &Id::new(2).unwrap()).map_err(fail)?
            .set(Revision::note().map_err(fail)?, &id).map_err(fail)?).map_err(fail)?;
        assert!(child.is_some());
        Err::<(), _>(String::from("synthetic rollback"))
    });
    assert!(
        matches!(result, Err(pack_db::TransactionError::Operation(ref error)) if error == "synthetic rollback")
    );
    assert!(db.all(Revision::select(pack_db::PageLimit::new(10).unwrap()).map_err(fail)?).map_err(fail)?.is_empty());
    let deleted = db
        .delete(Note::delete(Note::id().map_err(fail)?, &id).map_err(fail)?.expect_version(Id::new(2).unwrap()).map_err(fail)?)
        .map_err(fail)?;
    assert!(deleted.is_some());
    assert!(db
        .all(Note::select(pack_db::PageLimit::new(10).unwrap()).map_err(fail)?)
        .map_err(fail)?
        .is_empty());
    db.insert(
        Note::insert()
            .map_err(fail)?
            .set(Note::id().map_err(fail)?, &id)
            .map_err(fail)?
            .set(Note::done().map_err(fail)?, &true)
            .map_err(fail)?,
    )
    .map_err(fail)?;
    Ok(())
}
fn verify<D: Database>(db: &D) -> Result<(), String>
where
    D::Error: std::fmt::Debug,
{
    let rows = db
        .all(Note::select(pack_db::PageLimit::new(10).unwrap()).map_err(fail)?)
        .map_err(fail)?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, Id::new(1).unwrap());
    assert!(rows[0].done);
    Ok(())
}
fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.len() != 3 {
        return Err("usage: native-noteslite sqlite FILE|pg PORT exercise|verify".into());
    }
    match args[0].as_str() {
        "sqlite" => {
            let db =
                adapter::Sqlite::open(args[1].clone()).map_err(|e| format!("SQLite setup: {e}"))?;
            db.migrate(&[Migration::new(
                1,
                "portable",
                "CREATE TABLE public.noteslite(id INTEGER PRIMARY KEY, done INTEGER NOT NULL,version INTEGER NOT NULL DEFAULT 1); CREATE TABLE public.noteslite_revision(id INTEGER PRIMARY KEY,note INTEGER NOT NULL REFERENCES noteslite(id))",
            )])
            .map_err(fail)?;
            if args[2] == "exercise" {
                exercise(&db)
            } else if args[2] == "verify" {
                verify(&db)
            } else {
                Err("unknown operation".into())
            }
        }
        "pg" => {
            let port = args[1]
                .parse()
                .map_err(|_| String::from("invalid PostgreSQL port"))?;
            let db = pack_db::Postgres::new(port, "postgres", "postgres")
                .map_err(|e| format!("PostgreSQL setup: {e:?}"))?;
            db.migrate(&[Migration::new(
                1,
                "portable",
                "CREATE TABLE public.noteslite(id BIGINT PRIMARY KEY, done BOOLEAN NOT NULL,version BIGINT NOT NULL DEFAULT 1); CREATE TABLE public.noteslite_revision(id BIGINT PRIMARY KEY,note BIGINT NOT NULL REFERENCES noteslite(id))",
            )])
            .map_err(|e| format!("PostgreSQL connect/migrate: {e:?}"))?;
            if args[2] == "exercise" {
                exercise(&db)
            } else if args[2] == "verify" {
                verify(&db)
            } else {
                Err("unknown operation".into())
            }
        }
        _ => Err("unsupported backend; choose pg or sqlite".into()),
    }
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1)
    }
}
