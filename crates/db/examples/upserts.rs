//! Run scripts/showcase upserts against a fresh disposable PostgreSQL.
use pack_db::schema::{BigInt, Change, Column, IndexPredicate, Kind, Table, Text as SqlText};
use pack_db::{
    model, BuildError, Conflict, Database, Id, Insert, Migration, Postgres, PostgresSchema, Text,
    TransactionError, WriteError,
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

fn main() {
    let db = Postgres::new(5432, "pack", "postgres").unwrap();
    install(&db);
    exercise(&db).unwrap();
}
