//! Run scripts/showcase bulk on a fresh disposable PostgreSQL server.
use pack_db::schema::{BigInt, Change, Column, Kind, Table, Text as SqlText};
use pack_db::validate::inclusion;
use pack_db::{
    model, BatchCursor, BuildError, BulkSession, Conflict, ConstraintKind, Database, FieldCode,
    FieldError, Id, Insert, Isolation, Migration, Order, PageLimit, Postgres, PostgresSchema,
    ReturningSession, RowError, Select, Session, Text, TransactionError, TransactionIsolation,
    WriteError,
};

model! {
    pub struct Stock("stock") {
        pub id: Id,
        pub sku: Text(24),
        pub depot: Id => "depot_id",
        pub aisle: Option<Text>(8),
        #[validate(inclusion(&["pending", "ready"]))]
        pub state: Text(7),
        pub version: Id,
    }
}

fn install(db: &Postgres<'_>) {
    let stock = Table::new("stock")
        .add("id", Kind::Identity)
        .column(Column::new("sku", SqlText::new().printable(24)).unique())
        .add("depot_id", BigInt::new().positive())
        .column(Column::new("aisle", SqlText::new().printable(8)).nullable())
        .add(
            "state",
            SqlText::new()
                .one_of(&["pending", "ready"])
                .default_value("pending"),
        )
        .add("version", BigInt::new().positive().default_value(1));
    let migration =
        Migration::schema(1, "stock", PostgresSchema, &[Change::CreateTable(stock)]).unwrap();
    db.migrate(&[migration]).unwrap();
}

fn item(sku: &str, depot: Id, aisle: Option<&str>) -> Result<Insert<Stock>, BuildError> {
    let row = Stock::insert()?
        .set(Stock::sku()?, &Stock::sku()?.cast(sku.as_bytes()).unwrap())?
        .set(Stock::depot()?, &depot)?
        .constraint(ConstraintKind::Unique, Stock::sku()?, "stock_sku_key")?;
    match aisle {
        Some(name) => row.set(
            Stock::aisle()?,
            &Stock::aisle()?.cast(name.as_bytes()).unwrap(),
        ),
        None => row.set_null(Stock::aisle()?),
    }
}

// A fulfillment job accepts only ready stock. An existing pending item
// may still be returned by an upsert that replaces just the aisle.
model! {
    pub struct ReadyStock("stock") {
        pub sku: Text(24),
        pub depot: Id => "depot_id",
        pub aisle: Text(8),
        #[validate(inclusion(&["ready"]))]
        pub state: Text(7),
    }
}

fn rejected_return(db: &Postgres<'_>, depot: Id) -> Result<(), BuildError> {
    let mut rows = Vec::new();
    for sku in ["pick-1", "pick-2", "pick-3", "pick-4", "south"] {
        let row = ReadyStock::insert()?
            .set(
                ReadyStock::sku()?,
                &ReadyStock::sku()?.cast(sku.as_bytes()).unwrap(),
            )?
            .set(ReadyStock::depot()?, &depot)?
            .set(
                ReadyStock::aisle()?,
                &ReadyStock::aisle()?.cast(b"C").unwrap(),
            )?
            .set(
                ReadyStock::state()?,
                &ReadyStock::state()?.cast(b"ready").unwrap(),
            )?
            .on_conflict(Conflict::on(ReadyStock::sku()?).replace(ReadyStock::aisle()?)?)?;
        rows.push(row);
    }
    let result = db.insert_all_returning(rows, PageLimit::new(5).unwrap());
    assert_eq!(
        result.err(),
        Some(TransactionError::Operation(WriteError::DecodeAt {
            row: 4,
            error: RowError::Invalid {
                column: 3,
                code: FieldCode::NotIncluded
            },
        }))
    );
    println!("The fifth stored record failed validation. Both statements rolled back.");
    Ok(())
}

fn returned_stock(db: &Postgres<'_>) -> Result<(), BuildError> {
    let depot = Id::new(3).unwrap();
    let five = PageLimit::new(5).unwrap();
    let skip = |sku: &str| item(sku, depot, None)?.on_conflict_do_nothing(Stock::sku()?);
    let rows = |last: &str| -> Result<Vec<_>, BuildError> {
        Ok(vec![
            skip("a")?,
            skip("b")?,
            skip("c")?,
            skip("d")?,
            skip("e")?,
            skip(last)?,
        ])
    };
    // An excess row in the second statement aborts both statements.
    assert!(matches!(
        db.insert_all_returning(rows("f")?, five),
        Err(TransactionError::Rollback {
            operation: WriteError::Adapter(pack_db::postgres::Error::TooManyRows),
            ..
        })
    ));
    // The first five inserts must still be possible. The last row now conflicts.
    let saved = db.insert_all_returning(rows("south")?, five).unwrap();
    assert_eq!(saved.len(), 5);
    assert!(saved.iter().all(|s| s.depot == depot
        && s.aisle.is_none()
        && s.state.as_bytes() == b"pending"
        && s.version.get() == 1));
    assert!(db
        .insert_all_returning(rows("south")?, five)
        .unwrap()
        .is_empty());

    let ready = Stock::state()?.cast(b"ready").unwrap();
    let change = Stock::update(Stock::depot()?, &depot)?
        .optimistic_lock(Stock::version()?, Id::new(1).unwrap())?
        .set(Stock::state()?, &ready)?;
    let changed = db.update_all_returning(change, five).unwrap();
    assert_eq!(changed.len(), 5);
    assert!(changed
        .iter()
        .all(|s| s.version.get() == 2 && s.state == ready));
    let remove = || Stock::delete(Stock::depot()?, &depot)?.filter(Stock::state()?, &ready);
    let deleted = db
        .transaction(|tx| tx.delete_all_returning(remove()?, five))
        .unwrap();
    assert_eq!(deleted.len(), 5);
    for record in saved {
        assert!(deleted
            .iter()
            .any(|s| s.sku == record.sku && s.version.get() == 2));
    }
    assert!(db.delete_all_returning(remove()?, five).unwrap().is_empty());
    println!("Five records returned after insert, update and delete. Conflicts used no slots.");
    Ok(())
}

fn inventory(depot: Id) -> Result<Select<Stock>, BuildError> {
    let mut query = Stock::select(PageLimit::new(10).unwrap())?;
    query
        .eq(&Stock::depot()?, &depot)?
        .order_by(&Stock::sku()?, Order::Asc)?;
    Ok(query)
}

fn stock_batches(
    depot: Id,
    direction: Order,
    after: Option<Id>,
) -> Result<BatchCursor<Stock>, BuildError> {
    let mut query = Stock::select(PageLimit::new(16).unwrap())?;
    query.eq(&Stock::depot()?, &depot)?;
    query.batches(Stock::id()?, direction, after)
}

fn audit(db: &Postgres<'_>, depot: Id) -> Result<(), BuildError> {
    // The first page fixes the snapshot. A second connection adds a record
    // that sorts after every existing ID and would enter a fresh scan.
    let mut tx = db.begin_at(Isolation::RepeatableRead).unwrap();
    let mut scan = stock_batches(depot, Order::Asc, None)?;
    let first = tx.next_batch(&mut scan).unwrap().unwrap();
    assert_eq!(first.len(), 16);
    let late = db.insert(item("late", depot, None)?).unwrap().unwrap();
    assert_eq!(db.count_all(inventory(depot)?).unwrap(), 72);
    let mut ids: Vec<_> = first.iter().map(|row| row.id).collect();
    while let Some(rows) = tx.next_batch(&mut scan).unwrap() {
        assert!(rows.len() <= 16);
        assert!(rows.iter().all(|row| row.depot == depot));
        ids.extend(rows.iter().map(|row| row.id));
    }
    tx.commit().unwrap();
    assert_eq!(ids.len(), 71);
    assert!(!ids.contains(&late.id));
    let remove = Stock::delete(Stock::id()?, &late.id)?.filter(Stock::depot()?, &depot)?;
    db.delete(remove).unwrap().unwrap();

    // A caller may checkpoint between pages and continue on a new connection.
    let mut descending = stock_batches(depot, Order::Desc, None)?;
    let head = db.next_batch(&mut descending).unwrap().unwrap();
    assert_eq!(head.len(), 16);
    let checkpoint = descending.last_seen();
    assert_eq!(checkpoint, head.last().map(|row| row.id));
    for row in head {
        assert_eq!(ids.pop(), Some(row.id));
    }
    let mut resumed = stock_batches(depot, Order::Desc, checkpoint)?;
    let mut sizes = Vec::new();
    while let Some(rows) = db.next_batch(&mut resumed).unwrap() {
        sizes.push(rows.len());
        for row in rows {
            assert_eq!(ids.pop(), Some(row.id));
        }
    }
    assert_eq!(sizes, [16, 16, 16, 7]);
    assert!(ids.is_empty());
    println!("Scanned 71 records in a stable snapshot. Resumed a reverse scan after 16 records and verified every ID.");
    Ok(())
}

// Scan depots in order, newest stock first inside each depot. The stock
// table is stable during this exercise, including across the restart.
fn depot_runs(db: &Postgres<'_>) -> Result<(), BuildError> {
    let page = PageLimit::new(16).unwrap();
    let keys = || Ok::<_, BuildError>((Stock::depot()?, Stock::id()?));
    let directions = (Order::Asc, Order::Desc);
    let mut scan = Stock::select(page)?.batches(keys()?, directions, None)?;
    let first = db.next_batch(&mut scan).unwrap().unwrap();
    let checkpoint = scan.last_seen().unwrap();
    assert_eq!(checkpoint, (first[15].depot, first[15].id));

    // The next stateless page and a resumed background job start at the same row.
    let next = Stock::select(page)?.page_by(keys()?, directions, Some(checkpoint))?;
    let second = db.all(next).unwrap();
    assert_eq!(second[0].depot, checkpoint.0);
    assert!(second[0].id < checkpoint.1);
    let mut resumed = Stock::select(page)?.batches(keys()?, directions, Some(checkpoint))?;
    let mut ids: Vec<_> = first.iter().map(|s| s.id).collect();
    while let Some(rows) = db.next_batch(&mut resumed).unwrap() {
        ids.extend(rows.iter().map(|s| s.id));
    }
    assert_eq!(ids.len(), 72);
    assert!(ids[16..32].iter().copied().eq(second.iter().map(|s| s.id)));

    // Two workers meet at a tuple inside one depot. Only the second owns the split.
    let mut tx = db.begin_at(Isolation::RepeatableRead).unwrap();
    let mut before = Stock::select(page)?.batches_in(keys()?, directions, ..checkpoint, None)?;
    let mut from = Stock::select(page)?.batches_in(keys()?, directions, checkpoint.., None)?;
    let mut partitioned = Vec::new();
    for worker in [&mut before, &mut from] {
        while let Some(rows) = tx.next_batch(worker).unwrap() {
            partitioned.extend(rows.iter().map(|s| s.id));
        }
    }
    assert_eq!(partitioned, ids);

    // Cross-check every ID against a single independent PostgreSQL sort.
    let expected = tx
        .query(
            "SELECT string_agg(id::text, ',' ORDER BY depot_id ASC, id DESC) FROM stock",
            &[],
            1,
        )
        .unwrap();
    let actual = ids
        .iter()
        .map(|id| id.get().to_string())
        .collect::<Vec<_>>()
        .join(",");
    assert_eq!(expected[0][0].as_deref(), Some(actual.as_bytes()));
    tx.commit().unwrap();
    println!(
        "Resumed inside one depot. Two adjacent ranges matched all 72 IDs in PostgreSQL order."
    );
    Ok(())
}

fn exercise(db: &Postgres<'_>) -> Result<(), BuildError> {
    let north = Id::new(1).unwrap();
    let south = Id::new(2).unwrap();
    let first = Id::new(1).unwrap();
    let second = Id::new(2).unwrap();
    let ready = Stock::state()?.cast(b"ready").unwrap();

    assert_eq!(db.insert_all::<Stock>(vec![]).unwrap(), 0);
    let mut rows = Vec::new();
    for n in 1..=70 {
        rows.push(item(&format!("part-{n}"), north, None)?);
    }
    rows.push(item("south", south, Some("B"))?);
    assert_eq!(db.insert_all(rows).unwrap(), 71);
    rejected_return(db, south)?;
    returned_stock(db)?;
    let skip = |sku: &str| item(sku, north, Some("A"))?.on_conflict_do_nothing(Stock::sku()?);
    assert_eq!(
        db.insert_all(vec![skip("part-1")?, skip("extra")?])
            .unwrap(),
        1
    );
    assert_eq!(db.insert_all(vec![skip("extra")?]).unwrap(), 0);
    println!("Imported 71 rows. Only one new SKU counted on replay.");

    audit(db, north)?;
    depot_runs(db)?;
    assert_eq!(db.count(inventory(north)?).unwrap(), 10);
    assert_eq!(db.count_all(inventory(north)?).unwrap(), 71);
    assert_eq!(db.count_all(inventory(south)?).unwrap(), 1);
    assert!(db.exists(inventory(north)?).unwrap());
    assert_eq!(
        db.first(inventory(north)?).unwrap().unwrap().sku.as_bytes(),
        b"extra"
    );
    assert_eq!(
        db.last(inventory(north)?).unwrap().unwrap().sku.as_bytes(),
        b"part-9"
    );
    println!("Ten rows on the page, 71 in the depot. First and last use SKU text order.");

    // Three bindings per row fit five rows per statement. The sixth conflicts.
    let mut invalid = Vec::new();
    for n in 1..=5 {
        invalid.push(item(&format!("failed-{n}"), south, None)?);
    }
    invalid.push(item("extra", south, None)?);
    let duplicate = TransactionError::Operation(WriteError::Field(FieldError {
        field: "sku",
        code: FieldCode::Constraint(ConstraintKind::Unique),
    }));
    assert_eq!(db.insert_all(invalid).unwrap_err(), duplicate);
    println!("A duplicate in the second statement rejected the batch.");

    // A real constraint rejection undoes both earlier operations on the same session.
    let undo = db.transaction(|tx| {
        let change = Stock::update(Stock::depot()?, &south)?.set(Stock::state()?, &ready)?;
        let changed = tx.update_all(change)?;
        let removed = tx.delete_all(Stock::delete(Stock::depot()?, &north)?)?;
        assert_eq!((changed, removed), (1, 71));
        assert!(!tx.exists(inventory(north)?).unwrap());
        assert_eq!(tx.count_all(inventory(north)?).unwrap(), 0);
        assert!(tx.last(inventory(north)?).unwrap().is_none());
        assert_eq!(db.count_all(inventory(north)?).unwrap(), 71);
        tx.insert_all(vec![item("south", north, None)?])
    });
    assert_eq!(undo.unwrap_err(), duplicate);
    assert_eq!(db.count_all(inventory(north)?).unwrap(), 71);

    let publish = || {
        Stock::update(Stock::depot()?, &north)?
            .optimistic_lock(Stock::version()?, first)?
            .set(Stock::state()?, &ready)
    };
    assert_eq!(db.update_all(publish()?).unwrap(), 71);
    assert_eq!(db.update_all(publish()?).unwrap(), 0);
    let clear = || {
        Stock::delete(Stock::depot()?, &north)?
            .filter(Stock::state()?, &ready)?
            .optimistic_lock(Stock::version()?, second)
    };
    assert_eq!(db.delete_all(clear()?).unwrap(), 71);
    assert_eq!(db.delete_all(clear()?).unwrap(), 0);
    assert_eq!(db.count(inventory(north)?).unwrap(), 0);
    assert!(!db.exists(inventory(north)?).unwrap());
    assert!(db.first(inventory(north)?).unwrap().is_none());
    println!("Updated and deleted 71 scoped rows. Stale and repeated operations affected zero.");
    Ok(())
}

fn main() {
    let db = Postgres::new(5432, "pack", "postgres").unwrap();
    install(&db);
    exercise(&db).unwrap();
}
