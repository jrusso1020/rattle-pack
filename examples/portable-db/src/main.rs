mod scalar_values;
mod ticket_edits;
mod ticket_pages;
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
fn verify_fixture<D: Database>(db: &D) -> Result<(), String>
where
    D::Error: std::fmt::Debug,
{
    ticket_edits::verify(db)?;
    scalar_values::verify(db)
}
fn page_entry(backend: &str, address: &str) -> Result<(), String> {
    const BOOTSTRAP: &str = "CREATE TABLE public.portable_tickets(id BIGINT PRIMARY KEY,queue BIGINT NOT NULL,priority BIGINT NOT NULL);CREATE TABLE public.portable_edits(id BIGINT PRIMARY KEY,payload BIGINT NOT NULL,version BIGINT NOT NULL DEFAULT 1);CREATE TABLE public.portable_history(id BIGINT PRIMARY KEY,ticket BIGINT NOT NULL REFERENCES portable_edits(id),version BIGINT NOT NULL,payload BIGINT NOT NULL,UNIQUE(ticket,version));INSERT INTO public.portable_edits VALUES(42,10,9223372036854775807);CREATE TABLE public.portable_scalars(id BIGINT PRIMARY KEY,flag BOOLEAN DEFAULT FALSE,note VARCHAR(64) DEFAULT 'fallback-note',label VARCHAR(64) NOT NULL DEFAULT 'fallback-label',version BIGINT NOT NULL DEFAULT 1)";
    match backend {
        "sqlite" => {
            let db = pack_sqlite::Sqlite::open(address).map_err(fail)?;
            db.migrate(&[Migration::new(1, "parity", BOOTSTRAP)])
                .map_err(fail)?;
            ticket_pages::check(&db)?;
            ticket_edits::check(&db)?;
            ticket_edits::race_checks(&db, backend == "sqlite")?;
            scalar_values::check(&db)
        }
        "pg" => {
            let db = pack_db::Postgres::new(address.parse().map_err(fail)?, "pages", "postgres")
                .map_err(fail)?;
            db.migrate(&[Migration::new(1, "parity", BOOTSTRAP)])
                .map_err(fail)?;
            ticket_pages::check(&db)?;
            ticket_edits::check(&db)?;
            ticket_edits::race_checks(&db, backend == "sqlite")?;
            scalar_values::check(&db)
        }
        "mysql" => {
            let port = address.parse().map_err(fail)?;
            let mut setup = pack_mysql_client::Connection::open(port).map_err(fail)?;
            assert_eq!(
                setup
                    .scalar("SELECT @@transaction_isolation", &[])
                    .map_err(fail)?,
                Some(b"REPEATABLE-READ".to_vec())
            );
            for sql in ["CREATE TABLE portable_tickets(id BIGINT PRIMARY KEY,queue BIGINT NOT NULL,priority BIGINT NOT NULL) ENGINE=InnoDB", "CREATE TABLE portable_edits(id BIGINT PRIMARY KEY,payload BIGINT NOT NULL,version BIGINT NOT NULL DEFAULT 1) ENGINE=InnoDB", "CREATE TABLE portable_history(id BIGINT PRIMARY KEY,ticket BIGINT NOT NULL,version BIGINT NOT NULL,payload BIGINT NOT NULL,UNIQUE(ticket,version),FOREIGN KEY(ticket) REFERENCES portable_edits(id)) ENGINE=InnoDB", "INSERT INTO portable_edits VALUES(42,10,9223372036854775807)", "CREATE TABLE portable_scalars(id BIGINT PRIMARY KEY,flag BOOLEAN DEFAULT FALSE,note VARCHAR(64) DEFAULT 'fallback-note',label VARCHAR(64) NOT NULL DEFAULT 'fallback-label',version BIGINT NOT NULL DEFAULT 1) ENGINE=InnoDB"] { setup.execute(sql,&[]).map_err(fail)?; }
            let db = pack_mysql_client::Mysql::open(port).map_err(fail)?;
            ticket_pages::check(&db)?;
            ticket_edits::check(&db)?;
            ticket_edits::race_checks(&db, backend == "sqlite")?;
            scalar_values::check(&db)
        }
        _ => Err("unsupported page backend".into()),
    }
}
fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.len() != 3 {
        return Err("usage: portable-db sqlite FILE|pg PORT exercise|verify".into());
    }
    if args[2] == "edit-verify" {
        return match args[0].as_str() {
            "pg" => verify_fixture(
                &pack_db::Postgres::new(args[1].parse().map_err(fail)?, "pages", "postgres")
                    .map_err(fail)?,
            ),
            "sqlite" => verify_fixture(&pack_sqlite::Sqlite::open(&args[1]).map_err(fail)?),
            "mysql" => verify_fixture(
                &pack_mysql_client::Mysql::open(args[1].parse().map_err(fail)?).map_err(fail)?,
            ),
            _ => Err("unsupported backend".into()),
        };
    }
    if args[2] == "pages" {
        return page_entry(&args[0], &args[1]);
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
