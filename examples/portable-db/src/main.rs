mod association_children;
mod association_joins;
mod decimal_values;
mod generated_values;
mod nested_create;
mod savepoint_recovery;
mod scalar_values;
mod ticket_edits;
mod owned_optimistic;
mod owned_version_delete;
mod bulk_insert;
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
    nested_create::verify(db)?;
    savepoint_recovery::verify(db)?;
    association_joins::check(db)?;
    association_children::check(db)?;
    ticket_edits::verify(db)?;
    owned_optimistic::verify(db)?;
    owned_version_delete::verify(db)?;
    bulk_insert::verify(db)?;
    scalar_values::verify(db)?;
    decimal_values::verify(db)?;
    generated_values::verify(db)
}
pack_db::model! { pub struct CallerGenerated("portable_generated") { pub id: Id, pub payload: Id, pub stamp: Id } }
pack_db::model! { pub struct BoundGenerated("portable_generated_bounds") { #[generated] pub id: Id, pub payload: Id } }
fn mysql_generated_checks(
    db: &pack_mysql_client::Mysql,
    setup: &mut pack_mysql_client::Connection,
) -> Result<(), String> {
    assert!(db
        .insert(
            CallerGenerated::insert()
                .map_err(fail)?
                .set(
                    CallerGenerated::payload().map_err(fail)?,
                    &Id::new(11).unwrap()
                )
                .map_err(fail)?
        )
        .is_err());
    let explicit = db
        .insert(
            CallerGenerated::insert()
                .map_err(fail)?
                .set(
                    CallerGenerated::id().map_err(fail)?,
                    &Id::new(10000).unwrap(),
                )
                .map_err(fail)?
                .set(
                    CallerGenerated::payload().map_err(fail)?,
                    &Id::new(11).unwrap(),
                )
                .map_err(fail)?,
        )
        .map_err(fail)?
        .ok_or("missing explicit row")?;
    assert_eq!(explicit.id, Id::new(10000).unwrap());
    db.delete(
        CallerGenerated::delete(CallerGenerated::id().map_err(fail)?, &explicit.id)
            .map_err(fail)?,
    )
    .map_err(fail)?;
    setup.execute("CREATE TABLE portable_generated_bounds(id BIGINT UNSIGNED AUTO_INCREMENT PRIMARY KEY,payload BIGINT NOT NULL) ENGINE=InnoDB AUTO_INCREMENT=9223372036854775808", &[]).map_err(fail)?;
    assert!(db
        .insert(
            BoundGenerated::insert()
                .map_err(fail)?
                .set(
                    BoundGenerated::payload().map_err(fail)?,
                    &Id::new(17).unwrap()
                )
                .map_err(fail)?
        )
        .is_err());
    assert_eq!(
        setup
            .scalar("SELECT COUNT(*) FROM portable_generated_bounds", &[])
            .map_err(fail)?,
        Some(b"0".to_vec())
    );
    assert_eq!(
        setup
            .scalar("SELECT MIN(id) FROM portable_generated_side", &[])
            .map_err(fail)?,
        Some(b"9000".to_vec())
    );
    Ok(())
}
fn page_entry(backend: &str, address: &str) -> Result<(), String> {
    macro_rules! bootstrap { ($clock:literal) => { concat!("CREATE TABLE public.portable_child_events(id BIGINT PRIMARY KEY,child BIGINT NULL,scope BIGINT NOT NULL,value BIGINT NULL);INSERT INTO public.portable_child_events VALUES(201,9,7,5),(101,8,7,NULL),(202,NULL,7,9),(100,8,7,4),(200,9,7,NULL),(102,8,6,9),(203,2,7,7);CREATE TABLE public.portable_families(id BIGINT PRIMARY KEY);CREATE TABLE public.portable_children(id BIGINT PRIMARY KEY,family BIGINT NULL,scope BIGINT NOT NULL,value BIGINT NULL);INSERT INTO public.portable_families VALUES(1),(2),(3);INSERT INTO public.portable_children VALUES(4,2,9,7),(8,2,8,8),(2,2,9,NULL),(6,NULL,9,6),(9,3,8,9);CREATE TABLE public.portable_bulk_rows(id BIGINT PRIMARY KEY,value BIGINT NOT NULL,optional BIGINT NULL);CREATE TABLE public.portable_version_deletes(id BIGINT PRIMARY KEY,owner BIGINT NOT NULL,payload BIGINT NOT NULL,version BIGINT NOT NULL);CREATE TABLE public.portable_delete_audit(id BIGINT PRIMARY KEY,value BIGINT NOT NULL);CREATE TABLE public.portable_owned_edits(id BIGINT PRIMARY KEY,payload BIGINT NOT NULL,version BIGINT NOT NULL DEFAULT 1,owner BIGINT NOT NULL DEFAULT 9);CREATE TABLE public.portable_owned_history(id BIGINT PRIMARY KEY,ticket BIGINT NOT NULL REFERENCES portable_owned_edits(id),version BIGINT NOT NULL,payload BIGINT NOT NULL,UNIQUE(ticket,version));CREATE TABLE public.portable_tickets(id BIGINT PRIMARY KEY,queue BIGINT NOT NULL,priority BIGINT NOT NULL);CREATE TABLE public.portable_edits(id BIGINT PRIMARY KEY,payload BIGINT NOT NULL,version BIGINT NOT NULL DEFAULT 1);CREATE TABLE public.portable_history(id BIGINT PRIMARY KEY,ticket BIGINT NOT NULL REFERENCES portable_edits(id),version BIGINT NOT NULL,payload BIGINT NOT NULL,UNIQUE(ticket,version));INSERT INTO public.portable_edits VALUES(42,10,9223372036854775807);CREATE TABLE public.portable_scalars(id BIGINT PRIMARY KEY,due DATE DEFAULT '2000-02-29',clock_time ", $clock, " DEFAULT '12:34:56.123456',flag BOOLEAN DEFAULT FALSE,note VARCHAR(64) DEFAULT 'fallback-note',label VARCHAR(64) NOT NULL DEFAULT 'fallback-label',version BIGINT NOT NULL DEFAULT 1)") }; }
    const BOOTSTRAP: &str = bootstrap!("TIME(6)");
    const SQLITE_BOOTSTRAP: &str = bootstrap!("TEXT");
    match backend {
        "sqlite" => {
            let db = pack_sqlite::Sqlite::open(address).map_err(fail)?;
            db.migrate(&[Migration::new(1, "parity", SQLITE_BOOTSTRAP), Migration::new(2, "generated", "CREATE TABLE public.portable_savepoint_rows(id INTEGER PRIMARY KEY,label VARCHAR(20) NOT NULL UNIQUE);CREATE TABLE public.portable_nested_boards(id INTEGER PRIMARY KEY,name VARCHAR(20) NOT NULL);CREATE TABLE public.portable_nested_entries(id INTEGER PRIMARY KEY,board BIGINT NOT NULL REFERENCES portable_nested_boards(id),title VARCHAR(8) NOT NULL,UNIQUE(board,title));CREATE TABLE public.portable_generated(id INTEGER PRIMARY KEY,payload BIGINT NOT NULL UNIQUE,stamp BIGINT NOT NULL DEFAULT 19);CREATE TABLE public.portable_invoices(id BIGINT PRIMARY KEY,amount TEXT NOT NULL DEFAULT '12.3400',rebate TEXT DEFAULT '1.2500')")])
                .map_err(fail)?;
            nested_create::check(&db)?;
            savepoint_recovery::check(&db)?;
            ticket_pages::check(&db)?;
            association_joins::check(&db)?;
            association_children::check(&db)?;
            ticket_edits::check(&db)?;
            owned_optimistic::check(&db)?;
            owned_version_delete::check(&db)?;
            bulk_insert::check(&db)?;
            ticket_edits::race_checks(&db, backend == "sqlite")?;
            scalar_values::check(&db)?;
            decimal_values::check(&db)?;
            generated_values::check(&db)
        }
        "pg" => {
            let db = pack_db::Postgres::new(address.parse().map_err(fail)?, "pages", "postgres")
                .map_err(fail)?;
            db.migrate(&[Migration::new(1, "parity", BOOTSTRAP), Migration::new(2, "generated", "CREATE TABLE public.portable_savepoint_rows(id BIGINT PRIMARY KEY,label VARCHAR(20) NOT NULL UNIQUE);CREATE TABLE public.portable_nested_boards(id BIGINT GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,name VARCHAR(20) NOT NULL);CREATE TABLE public.portable_nested_entries(id BIGINT GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,board BIGINT NOT NULL REFERENCES portable_nested_boards(id),title VARCHAR(8) NOT NULL,UNIQUE(board,title));CREATE TABLE public.portable_generated(id BIGINT GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,payload BIGINT NOT NULL UNIQUE,stamp BIGINT NOT NULL DEFAULT 19);CREATE TABLE public.portable_invoices(id BIGINT PRIMARY KEY,amount NUMERIC(18,4) NOT NULL DEFAULT '12.3400',rebate NUMERIC(18,4) DEFAULT '1.2500')")])
                .map_err(fail)?;
            nested_create::check(&db)?;
            savepoint_recovery::check(&db)?;
            ticket_pages::check(&db)?;
            association_joins::check(&db)?;
            association_children::check(&db)?;
            ticket_edits::check(&db)?;
            owned_optimistic::check(&db)?;
            owned_version_delete::check(&db)?;
            bulk_insert::check(&db)?;
            ticket_edits::race_checks(&db, backend == "sqlite")?;
            scalar_values::check(&db)?;
            decimal_values::check(&db)?;
            generated_values::check(&db)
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
            // Static MySQL DDL is installed by check.py over CLI text protocol.
            let db = pack_mysql_client::Mysql::open(port).map_err(fail)?;
            nested_create::check(&db).map_err(|e| format!("MySQL pages/nested create: {e}"))?;
            savepoint_recovery::check(&db)?;
            association_joins::check(&db)?;
            association_children::check(&db)?;
            ticket_pages::check(&db).map_err(|e| format!("MySQL pages/ticket pages: {e}"))?;
            ticket_edits::check(&db).map_err(|e| format!("MySQL pages/version/history: {e}"))?;
            owned_optimistic::check(&db)?;
            owned_version_delete::check(&db)?;
            bulk_insert::check(&db)?;
            ticket_edits::race_checks(&db, backend == "sqlite")
                .map_err(|e| format!("MySQL pages/concurrent classification: {e}"))?;
            scalar_values::check(&db).map_err(|e| format!("MySQL pages/scalars/Date: {e}"))?;
            decimal_values::check(&db).map_err(|e| format!("MySQL pages/exact Decimal: {e}"))?;
            generated_values::check(&db)
                .map_err(|e| format!("MySQL pages/generated/defaults: {e}"))?;
            mysql_generated_checks(&db, &mut setup)
                .map_err(|e| format!("MySQL pages/generated negative cases: {e}"))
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
