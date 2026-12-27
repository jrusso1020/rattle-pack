use pack_db::{model, Database, Id, Migration, WriteSession};
model! { pub struct Item("portable_items") { pub id: Id, pub done: bool } }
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
            Item::insert()
                .map_err(fail)?
                .set(Item::id().map_err(fail)?, &id)
                .map_err(fail)?
                .set(Item::done().map_err(fail)?, &false)
                .map_err(fail)?,
        )
        .map_err(fail)?
        .ok_or("insert missing")?;
    assert_eq!(row.id, id);
    let row = db
        .update(
            Item::update(Item::id().map_err(fail)?, &id)
                .map_err(fail)?
                .set(Item::done().map_err(fail)?, &true)
                .map_err(fail)?,
        )
        .map_err(fail)?
        .ok_or("update missing")?;
    assert!(row.done);
    let rows = db
        .all(Item::select(pack_db::PageLimit::new(10).unwrap()).map_err(fail)?)
        .map_err(fail)?;
    assert_eq!(rows.len(), 1);
    assert!(rows[0].done);
    let result = db.transaction(|tx| {
        tx.insert(
            Item::insert()
                .map_err(fail)?
                .set(Item::id().map_err(fail)?, &Id::new(2).unwrap())
                .map_err(fail)?
                .set(Item::done().map_err(fail)?, &false)
                .map_err(fail)?,
        )
        .map_err(fail)?;
        Err::<(), _>(String::from("synthetic rollback"))
    });
    assert!(
        matches!(result, Err(pack_db::TransactionError::Operation(ref error)) if error == "synthetic rollback")
    );
    let deleted = db
        .delete(Item::delete(Item::id().map_err(fail)?, &id).map_err(fail)?)
        .map_err(fail)?;
    assert!(deleted.is_some());
    assert!(db
        .all(Item::select(pack_db::PageLimit::new(10).unwrap()).map_err(fail)?)
        .map_err(fail)?
        .is_empty());
    db.insert(
        Item::insert()
            .map_err(fail)?
            .set(Item::id().map_err(fail)?, &id)
            .map_err(fail)?
            .set(Item::done().map_err(fail)?, &true)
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
        .all(Item::select(pack_db::PageLimit::new(10).unwrap()).map_err(fail)?)
        .map_err(fail)?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, Id::new(1).unwrap());
    assert!(rows[0].done);
    Ok(())
}
fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.len() != 3 {
        return Err("usage: portable-db sqlite FILE|pg PORT exercise|verify".into());
    }
    match args[0].as_str() {
        "sqlite" => {
            let db =
                pack_sqlite::Sqlite::open(&args[1]).map_err(|e| format!("SQLite setup: {e}"))?;
            db.migrate(&[Migration::new(
                1,
                "portable",
                "CREATE TABLE public.portable_items(id INTEGER PRIMARY KEY, done INTEGER NOT NULL)",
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
                "CREATE TABLE public.portable_items(id BIGINT PRIMARY KEY, done BOOLEAN NOT NULL)",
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
