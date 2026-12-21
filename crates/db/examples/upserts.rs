//! Run scripts/showcase upserts against a fresh disposable PostgreSQL.
use pack_db::schema::{BigInt, Change, Column, IndexPredicate, Kind, Table, Text as SqlText};
use pack_db::{
    model, BuildError, Conflict, Creation, Database, Id, Insert, Migration, Postgres,
    PostgresSchema, Session, Text, TransactionError, WriteError, WriteSession,
};

model! {
    pub struct Price("prices") {
        pub id: Id,
        pub supplier: Id => "supplier_id",
        pub sku: Text(24),
        pub reference: Text(24),
        pub cents: i64,
        pub retired: Option<Id> => "retired_in",
    }
}

fn install(db: &Postgres<'_>) {
    let prices = Table::new("prices")
        .add("id", Kind::Identity)
        .add("supplier_id", BigInt::new().positive())
        .add("sku", SqlText::new().printable(24))
        .add("reference", SqlText::new().printable(24))
        .add("cents", BigInt::new().positive())
        .column(Column::new("retired_in", BigInt::new().positive()).nullable());
    let migration = Migration::schema(
        1,
        "catalog",
        PostgresSchema,
        &[
            Change::CreateTable(prices),
            Change::Index {
                name: "current_price",
                table: "prices",
                columns: &["supplier_id", "sku"],
                unique: true,
                predicate: Some(IndexPredicate::IsNull("retired_in")),
            },
            Change::Index {
                name: "supplier_reference",
                table: "prices",
                columns: &["supplier_id", "reference"],
                unique: true,
                predicate: None,
            },
        ],
    )
    .unwrap();
    db.migrate(&[migration]).unwrap();
}

fn price(
    supplier: Id,
    sku: &str,
    reference: &str,
    cents: i64,
) -> Result<Insert<Price>, BuildError> {
    Price::insert()?
        .set(Price::supplier()?, &supplier)?
        .set(Price::sku()?, &Price::sku()?.cast(sku.as_bytes()).unwrap())?
        .set(
            Price::reference()?,
            &Price::reference()?.cast(reference.as_bytes()).unwrap(),
        )?
        .set(Price::cents()?, &cents)
}

fn current() -> Result<Conflict<Price>, BuildError> {
    Conflict::on(Price::supplier()?)
        .and(Price::sku()?)?
        .where_null(Price::retired()?)
}

fn quote(
    supplier: Id,
    sku: &str,
    reference: &str,
    cents: i64,
) -> Result<Insert<Price>, BuildError> {
    price(supplier, sku, reference, cents)?.on_conflict(current()?.replace(Price::cents()?)?)
}

fn exercise(db: &Postgres<'_>) -> Result<(), BuildError> {
    let first = Id::new(1).unwrap();
    let second = Id::new(2).unwrap();
    let old = price(first, "bolt", "archive", 80)?.set(Price::retired()?, &first)?;
    db.insert(old).unwrap().unwrap();
    let original = db
        .insert(quote(first, "bolt", "original", 100)?)
        .unwrap()
        .unwrap();
    let changed = db
        .insert(quote(first, "bolt", "ignored", 120)?)
        .unwrap()
        .unwrap();
    assert_eq!(changed.id, original.id);
    assert_eq!(changed.reference, original.reference);
    assert_eq!(changed.cents, 120);
    let skip = price(first, "bolt", "skip", 1)?.on_conflict(current()?)?;
    assert!(db.insert(skip).unwrap().is_none());
    println!("Updated cents only. The active row kept its identity and reference.");

    let quotes = vec![
        quote(first, "bolt", "ignored", 125)?,
        quote(first, "nut", "new", 50)?,
        quote(second, "bolt", "original", 150)?,
    ];
    assert_eq!(db.insert_all(quotes).unwrap(), 3);
    println!("Applied one replacement and two new prices across two suppliers.");

    // PostgreSQL can infer the full reference index for this partial target.
    // Neither a retired existing row nor a retired proposal should be updated.
    let by_reference = || {
        Conflict::on(Price::supplier()?)
            .and(Price::reference()?)?
            .where_null(Price::retired()?)?
            .replace(Price::cents()?)
    };
    let archived = price(first, "other", "archive", 999)?.on_conflict(by_reference()?)?;
    assert!(db.insert(archived).unwrap().is_none());
    let retired = price(first, "other", "original", 999)?
        .set(Price::retired()?, &second)?
        .on_conflict(by_reference()?)?;
    assert_eq!(db.insert_all(vec![retired]).unwrap(), 0);

    // Four bindings per quote put the repeated target in a separate statement.
    let duplicate = vec![
        quote(first, "bolt", "one", 900)?,
        quote(first, "x", "two", 901)?,
        quote(first, "y", "three", 902)?,
        quote(first, "z", "four", 903)?,
        quote(first, "bolt", "five", 904)?,
    ];
    assert_eq!(
        db.insert_all(duplicate),
        Err(TransactionError::Operation(WriteError::Build(
            BuildError::DuplicateConflictKey { row: 4 }
        )))
    );

    // An unrelated unique reference must still reject the entire import.
    let invalid = vec![
        quote(first, "bolt", "incoming", 900)?,
        quote(first, "washer", "archive", 901)?,
    ];
    assert!(matches!(db.insert_all(invalid),
        Err(TransactionError::Operation(WriteError::Adapter(
            pack_db::postgres::Error::Constraint(v)
        ))) if v.matches("public", "prices", "supplier_reference")
    ));
    println!("Skipped out-of-scope replacements, rejected duplicate keys and rolled back a reference conflict.");
    Ok(())
}

fn active(
    supplier: Id,
    sku: &str,
    reference: &str,
    cents: i64,
) -> Result<Insert<Price>, BuildError> {
    price(supplier, sku, reference, cents)?.set_null(Price::retired()?)
}

fn resolve_existing(db: &Postgres<'_>) -> Result<(), BuildError> {
    let supplier = Id::new(1).unwrap();
    let proposal = || active(supplier, "bolt", "unused", 500);
    for result in [
        db.find_or_create(proposal()?, current()?),
        db.create_or_find(proposal()?, current()?),
    ] {
        let Creation::Found(existing) = result.unwrap() else {
            panic!("expected the stored quote");
        };
        assert_eq!(existing.reference.as_bytes(), b"original");
        assert_eq!(existing.cents, 125);
        assert!(existing.retired.is_none());
    }

    let archived = price(supplier, "bolt", "archive", 999)?.set(Price::retired()?, &supplier)?;
    let reference = Conflict::on(Price::supplier()?)
        .and(Price::reference()?)?
        .where_not_null(Price::retired()?)?;
    assert!(matches!(
        db.create_or_find(archived, reference),
        Ok(Creation::Found(row)) if row.cents == 80 && row.retired == Some(supplier)
    ));

    // A broader index can skip insertion even when the scoped read has no match.
    let scoped = Conflict::on(Price::supplier()?)
        .and(Price::reference()?)?
        .where_null(Price::retired()?)?;
    assert!(matches!(
        db.create_or_find(active(supplier, "other", "archive", 999)?, scoped),
        Err(TransactionError::Operation(WriteError::ConflictNotFound))
    ));
    assert!(matches!(
        db.find_or_create(active(supplier, "other", "archive", 999)?, current()?),
        Err(TransactionError::Operation(WriteError::Adapter(
            pack_db::postgres::Error::Constraint(v)
        ))) if v.matches("public", "prices", "supplier_reference")
    ));
    println!(
        "Both strategies found the stored quote without replacing it or returning archived data."
    );
    Ok(())
}

// Hold one uncommitted insertion until PostgreSQL confirms another session
// is waiting on this transaction. No timing assumption decides the winner.
fn concurrent_quote(db: &Postgres<'_>, supplier: Id, commit: bool) -> Result<(), BuildError> {
    use std::time::{Duration, Instant};
    let mut first = db.begin().unwrap();
    let Creation::Created(leader) = first
        .create_or_find(active(supplier, "gear", "leader", 200)?, current()?)
        .unwrap()
    else {
        panic!("new key expected");
    };

    let waiting = std::thread::spawn(move || {
        let second = Postgres::new(5432, "pack", "postgres").unwrap();
        second
            .find_or_create(
                active(supplier, "gear", "contender", 250).unwrap(),
                current().unwrap(),
            )
            .unwrap()
    });
    let started = Instant::now();
    loop {
        let rows = first.query(
            "SELECT EXISTS (SELECT 1 FROM pg_catalog.pg_locks WHERE NOT granted AND pg_backend_pid() = ANY(pg_blocking_pids(pid)))",
            &[], 1
        ).unwrap();
        if rows == [vec![Some(b"t".to_vec())]] {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "no blocked writer observed"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    if commit {
        first.commit().unwrap();
    } else {
        first.rollback().unwrap();
    }
    match (commit, waiting.join().unwrap()) {
        (true, Creation::Found(row)) => {
            assert_eq!(row.id, leader.id);
            assert_eq!(row.cents, 200);
            println!("The blocked writer found the first writer's committed price.");
        }
        (false, Creation::Created(row)) => {
            assert_ne!(row.id, leader.id);
            assert_eq!(row.cents, 250);
            println!("The blocked writer created its own price after rollback.");
        }
        _ => panic!("unexpected result after contention"),
    }
    Ok(())
}

fn main() {
    let db = Postgres::new(5432, "pack", "postgres").unwrap();
    install(&db);
    exercise(&db).unwrap();
    resolve_existing(&db).unwrap();
    concurrent_quote(&db, Id::new(3).unwrap(), true).unwrap();
    concurrent_quote(&db, Id::new(4).unwrap(), false).unwrap();
}
