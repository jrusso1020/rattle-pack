//! Run scripts/showcase bulk on a fresh disposable PostgreSQL server.
use pack_db::schema::{BigInt, Change, Column, Kind, Table, Text as SqlText, Uuid as SqlUuid};
use pack_db::validate::inclusion;
use pack_db::{
    model, BatchCursor, BuildError, BulkSession, Conflict, ConstraintKind, Database, FieldCode,
    FieldError, Id, Insert, Isolation, Migration, Order, PageLimit, Postgres, PostgresSchema,
    ReadQuery, ReturningSession, RowError, SavepointError, SavepointSession, Select, Session,
    StreamingSession, Text, Timestamp, TransactionError, TransactionIsolation, Uuid, WriteError,
    WriteSession,
};

model! {
    pub struct ImportRun("import_runs") {
        #[generated]
        pub id: Uuid,
        #[generated]
        pub started_at: Timestamp,
    }
}

model! {
    pub struct Stock("stock") {
        #[generated]
        pub id: Id,
        #[insert_only]
        pub sku: Text(24),
        pub depot: Id => "depot_id",
        pub aisle: Option<Text>(8),
        #[validate(inclusion(&["pending", "ready"]))]
        pub state: Text(7),
        pub version: Id,
        #[generated]
        pub ready_to_ship: bool,
        #[generated]
        pub created_at: Timestamp,
        #[updated_at]
        pub updated_at: Timestamp,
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
    let runs = Table::new("import_runs")
        .add("id", SqlUuid::new().generated())
        .add("started_at", Kind::Timestamp { default_now: true })
        .primary_key(&["id"]);
    let defaults = Migration::schema(
        2, "fulfillment", PostgresSchema, &[
            Change::CreateTable(runs),
            Change::Sql("ALTER TABLE public.stock ADD COLUMN ready_to_ship boolean GENERATED ALWAYS AS (state = 'ready' AND aisle IS NOT NULL) STORED;"),
        ]
    ).unwrap();
    let timestamps = Migration::schema(
        3,
        "stock_timestamps",
        PostgresSchema,
        &[
            Change::AddColumn("stock", Column::new("created_at", Kind::StatementTimestamp)),
            Change::AddColumn("stock", Column::new("updated_at", Kind::StatementTimestamp)),
        ],
    )
    .unwrap();
    db.migrate(&[migration, defaults, timestamps]).unwrap();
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
        #[insert_only]
        pub sku: Text(24),
        pub depot: Id => "depot_id",
        pub aisle: Text(8),
        #[validate(inclusion(&["ready"]))]
        pub state: Text(7),
        #[updated_at]
        pub updated_at: Timestamp,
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
        && s.created_at == s.updated_at
        && s.created_at == saved[0].created_at
        && !s.ready_to_ship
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
        .set(Stock::aisle()?, &Stock::aisle()?.cast(b"A").unwrap())?
        .set(Stock::state()?, &ready)?;
    let changed = db.update_all_returning(change, five).unwrap();
    assert_eq!(changed.len(), 5);
    assert!(changed
        .iter()
        .all(|s| s.version.get() == 2 && s.state == ready && s.ready_to_ship));

    assert!(changed
        .iter()
        .all(|s| s.created_at == saved[0].created_at && s.updated_at == changed[0].updated_at));
    let unchanged = changed[0]
        .edit(Stock::id()?)?
        .set(Stock::state()?, &ready)?;
    assert!(unchanged.into_update().is_none());

    replay_stock(db, depot, &saved)?;
    let remove = || Stock::delete(Stock::depot()?, &depot)?.filter(Stock::state()?, &ready);
    let deleted = db
        .transaction(|tx| tx.delete_all_returning(remove()?, five))
        .unwrap();
    assert_eq!(deleted.len(), 5);
    assert_eq!(deleted.iter().filter(|s| s.ready_to_ship).count(), 1);
    for record in saved {
        assert!(deleted
            .iter()
            .any(|s| s.sku == record.sku && s.version.get() == 2));
    }
    assert!(db.delete_all_returning(remove()?, five).unwrap().is_empty());
    println!("Five records returned after insert, update and delete. Conflicts used no slots.");
    Ok(())
}

fn replay_stock(db: &Postgres<'_>, depot: Id, saved: &[Stock]) -> Result<(), BuildError> {
    let five = PageLimit::new(5).unwrap();
    // Backdate this disposable fixture so equal clock ticks cannot hide a rewrite.
    let mut fixture = db.begin().unwrap();
    let touched = fixture.query(
        "UPDATE public.stock SET updated_at = '2000-01-01 00:00:00+00' WHERE depot_id=3 RETURNING id",
        &[],5
    ).unwrap();
    assert_eq!(touched.len(), 5);
    fixture.commit().unwrap();
    let old = Timestamp::parse(b"2000-01-01T00:00:00Z").unwrap();
    // Both gates must pass for a versioned replacement. Roll back the
    // newer import and check that all five original timestamps survive.
    let mut trial = db.begin().unwrap();
    let newer = |version| {
        item("b", depot, Some("B"))?
            .set(Stock::version()?, &version)?
            .on_conflict(
                Conflict::on(Stock::sku()?)
                    .where_not_null(Stock::state()?)?
                    .replace(Stock::aisle()?)?
                    .if_newer(Stock::version()?)?,
            )
    };
    assert!(trial.insert(newer(Id::new(2).unwrap())?).unwrap().is_none());
    let updated = trial.insert(newer(Id::new(3).unwrap())?).unwrap().unwrap();
    assert!(updated.updated_at > old);
    assert_eq!(updated.version.get(), 3);
    trial.rollback().unwrap();

    let ready = Stock::state()?.cast(b"ready").unwrap();
    let same = Stock::update(Stock::depot()?, &depot)?.set(Stock::state()?, &ready)?;
    let replay = db.update_all_returning(same, five).unwrap();
    assert_eq!(replay.len(), 5);
    assert!(replay.iter().all(|s| s.updated_at == old));

    // Preview a return to pending stock. The database supplies the state
    // and uses SQL NULL for the aisle, which has no declared default.
    let mut preview = db.begin().unwrap();
    let edit = replay[0].edit(Stock::id()?)?.set_default(Stock::state()?)?;
    let pending = preview
        .update(edit.into_update().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(pending.state.as_bytes(), b"pending");
    assert!(pending.updated_at > old && !pending.ready_to_ship);

    let reset = || {
        Stock::update(Stock::depot()?, &depot)?
            .optimistic_lock(Stock::version()?, Id::new(2).unwrap())?
            .set_default(Stock::state()?)?
            .set_default(Stock::aisle()?)
    };
    let reset_rows = preview.update_all_returning(reset()?, five).unwrap();
    assert_eq!(reset_rows.len(), 5);
    assert!(reset_rows.iter().all(|s| s.depot == depot
        && s.version.get() == 3
        && s.state.as_bytes() == b"pending"
        && s.aisle.is_none()
        && !s.ready_to_ship));
    assert_eq!(preview.update_all(reset()?).unwrap(), 0);
    preview.rollback().unwrap();
    println!("Previewed five default resets. The stale retry changed no rows.");

    // Losing an aisle blocks fulfillment even when the item is still ready.
    let upsert = |aisle| {
        item("a", depot, aisle)?.on_conflict(Conflict::on(Stock::sku()?).replace(Stock::aisle()?)?)
    };
    let same = db.insert(upsert(Some("A"))?).unwrap().unwrap();
    assert_eq!(same.updated_at, old);
    let blocked = db.insert(upsert(None)?).unwrap().unwrap();
    assert!(blocked.updated_at > old);
    assert_eq!(blocked.created_at, same.created_at);
    let unchanged = db.insert(upsert(None)?).unwrap().unwrap();
    assert_eq!(unchanged.updated_at, blocked.updated_at);
    let clear = Stock::update(Stock::depot()?, &depot)?.set_null(Stock::aisle()?)?;
    let changed = db.update_all_returning(clear, five).unwrap();
    assert_eq!(changed.len(), 5);
    assert!(changed
        .iter()
        .all(|s| s.updated_at > old && s.created_at == same.created_at));
    let restore = Stock::update(Stock::depot()?, &depot)?
        .filter(Stock::sku()?, &blocked.sku)?
        .set(Stock::aisle()?, &Stock::aisle()?.cast(b"A").unwrap())?;
    let restored = db.update(restore).unwrap().unwrap();
    assert!(restored.ready_to_ship);
    assert_eq!(restored.id, blocked.id);
    println!("Replays kept the original update time. A changed aisle advanced it without changing creation time.");
    assert!(blocked.state == ready && blocked.aisle.is_none() && !blocked.ready_to_ship);
    assert!(saved
        .iter()
        .any(|s| s.sku == blocked.sku && s.id == blocked.id));
    println!("PostgreSQL recomputed fulfillment after a bulk edit and an upsert.");
    Ok(())
}

fn inventory(depot: Id) -> Result<Select<Stock>, BuildError> {
    let mut query = Stock::select(PageLimit::new(10).unwrap())?;
    query
        .eq(&Stock::depot()?, &depot)?
        .order_by(&Stock::sku()?, Order::Asc)?;
    Ok(query)
}

fn depot_shortlists(db: &Postgres<'_>, north: Id, south: Id) -> Result<(), BuildError> {
    let depot = Stock::depot()?;
    let sku = Stock::sku()?;
    let aisle = Stock::aisle()?;
    let one = PageLimit::new(1).unwrap();
    let page = PageLimit::new(8).unwrap();

    // Apply the inner limit independently to each depot, then order the result.
    let mut first_two = Stock::select(PageLimit::new(2).unwrap())?;
    first_two.order_by(&sku, Order::Asc)?;
    let mut picks = Stock::select(page)?;
    picks
        .filter(sku.in_query(first_two.correlate(depot.eq_outer(depot))?, sku)?)?
        .order_by(&depot, Order::Asc)?
        .order_by(&sku, Order::Asc)?;
    let rows = db.pluck(picks, sku).unwrap();
    let names: Vec<_> = rows.iter().map(|name| name.as_bytes()).collect();
    assert_eq!(names, [b"extra".as_slice(), b"part-1", b"south"]);

    let mut last = Stock::select(one)?;
    last.order_by(&sku, Order::Desc)?;
    let mut picks = Stock::select(page)?;
    picks
        .filter(sku.eq_query(last.correlate(depot.eq_outer(depot))?, sku)?)?
        .order_by(&depot, Order::Asc)?;
    let rows = db.pluck(picks, sku).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].as_bytes(), b"part-9");
    assert_eq!(rows[1].as_bytes(), b"south");

    // B NOT IN (NULL) is unknown. B NOT IN an empty set is true.
    let missing = Id::new(3).unwrap();
    for source in [north, missing] {
        let mut empty_bins = Stock::select(one)?;
        empty_bins.eq(&depot, &source)?.filter(aisle.is_null())?;
        let mut outside = inventory(south)?;
        outside.filter(aisle.in_query(empty_bins, aisle)?.negate())?;
        assert_eq!(db.exists(outside).unwrap(), source == missing);
    }
    // An empty scalar selection acts like NULL even under negation.
    let mut empty = Stock::select(one)?;
    empty.eq(&depot, &missing)?;
    let mut different = inventory(south)?;
    different.filter(sku.eq_query(empty, sku)?.negate())?;
    assert!(!db.exists(different).unwrap());
    println!("Per-depot membership, scalar winners and SQL NULL semantics passed.");
    Ok(())
}

// Select the oldest unassigned item and a shelved item from the same
// four newest arrivals. A shipment from the other depot falls between them.
fn arrival_sample(db: &Postgres<'_>, north: Id) -> Result<(), BuildError> {
    let id = Stock::id()?;
    let sku = Stock::sku()?;
    let aisle = Stock::aisle()?;
    let one = PageLimit::new(1).unwrap();
    let mut incoming = Stock::select(PageLimit::new(4).unwrap())?;
    incoming
        .eq(&Stock::depot()?, &north)?
        .order_by(&id, Order::Desc)?;
    let recent = incoming
        .project((id, sku, aisle.optional()))?
        .cte("recent")?;

    let mut unassigned = recent.project((id, sku), one)?;
    unassigned
        .filter(aisle.is_null())?
        .order_by(&id, Order::Asc)?;
    let mut shelved = recent.project((id, sku), one)?;
    shelved
        .filter(aisle.eq(&Text::parse(b"A", 8).unwrap()))?
        .order_by(&id, Order::Asc)?;
    let mut sample = unassigned.union_all(shelved, PageLimit::new(2).unwrap())?;
    sample.order_by(&id, Order::Asc)?;

    let mut tx = db.begin().unwrap();
    let mut reads = 0;
    let rows = sample
        .run(tx.dialect(), |sql, params, cap| {
            reads += 1;
            tx.select(sql, params, cap)
        })
        .unwrap();
    assert_eq!(reads, 1);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].1.as_bytes(), b"part-68");
    assert_eq!(rows[1].1.as_bytes(), b"extra");
    tx.rollback().unwrap();
    println!("One SELECT sampled two aisle groups from the same four northern arrivals.");
    Ok(())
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

// SKU is unique, including among items without an assigned aisle.
fn aisle_pages(db: &Postgres<'_>, depot: Id) -> Result<(), BuildError> {
    let mut tx = db.begin().unwrap();
    tx.insert(item("Bolt", depot, Some("A"))?).unwrap().unwrap();
    tx.insert(item("Zinc", depot, Some("a"))?).unwrap().unwrap();
    let keys = (Stock::aisle()?.optional(), Stock::sku()?);
    let order = (Order::AscNullsLast, Order::Desc);
    let scope = || {
        let mut query = Stock::select(PageLimit::new(8).unwrap())?;
        query.eq(&Stock::depot()?, &depot)?;
        Ok::<_, BuildError>(query)
    };
    let mut scan = scope()?.batches(keys, order, None)?;
    let first = tx.next_batch(&mut scan).unwrap().unwrap();
    let checkpoint = scan.last_seen().unwrap();
    assert_eq!(checkpoint.0, None);
    let mut resumed = scope()?.batches(keys, order, Some(checkpoint))?;
    let mut ids: Vec<_> = first.iter().map(|s| s.id.get().to_string()).collect();
    while let Some(page) = tx.next_batch(&mut resumed).unwrap() {
        ids.extend(page.iter().map(|s| s.id.get().to_string()));
    }
    let expected = tx.query(
        r#"SELECT string_agg(id::text, ',' ORDER BY aisle COLLATE "C" ASC NULLS LAST, sku COLLATE "C" DESC) FROM stock WHERE depot_id=$1"#,
        &[depot.get().to_string().as_bytes()], 1,
    ).unwrap();
    assert_eq!(expected[0][0].as_deref(), Some(ids.join(",").as_bytes()));
    tx.rollback().unwrap();
    println!(
        "Resumed inside the unassigned aisle. All {} IDs matched PostgreSQL byte order.",
        ids.len()
    );
    Ok(())
}

// A single cursor keeps the declaration's snapshot even at Read Committed.
// A later statement in the same transaction can see the new arrival.
fn stream_stock(db: &Postgres<'_>, depot: Id) -> Result<(), BuildError> {
    use std::ops::ControlFlow::{Break, Continue};

    let mut tx = db.begin_at(Isolation::ReadCommitted).unwrap();
    let mut late = None;
    let mut count = 0;
    let mut previous: Option<Text> = None;
    let mut shipment = Some(item("zz-late", depot, None)?);
    let end = tx
        .stream_all(inventory(depot)?, |stock| {
            assert_eq!(stock.depot, depot);
            if let Some(last) = &previous {
                assert!(last.as_bytes() < stock.sku.as_bytes());
            }
            previous = Some(stock.sku);
            count += 1;
            if let Some(row) = shipment.take() {
                late = Some(db.insert(row).unwrap().unwrap().id);
            }
            Continue::<()>(())
        })
        .unwrap();
    assert_eq!(end, Continue(()));
    assert_eq!(count, 71);
    assert_eq!(tx.count_all(inventory(depot)?).unwrap(), 72);

    // Stop in the middle of the second fetch and return a typed result.
    let mut seen = 0;
    let found = tx
        .stream_fields(
            inventory(depot)?,
            (Stock::sku()?, Stock::aisle()?.optional()),
            |(sku, aisle)| {
                seen += 1;
                if sku.as_bytes() == b"part-2" {
                    Break(aisle)
                } else {
                    Continue(())
                }
            },
        )
        .unwrap();
    assert_eq!(found, Break(None));
    assert_eq!(seen, 13);
    let open = tx
        .query(
            "SELECT count(*) FROM pg_cursors WHERE name = 'pack_stream'",
            &[],
            1,
        )
        .unwrap();
    assert_eq!(open[0][0].as_deref(), Some(b"0".as_slice()));
    let remove = Stock::delete(Stock::id()?, &late.unwrap())?.filter(Stock::depot()?, &depot)?;
    tx.delete(remove).unwrap().unwrap();
    tx.commit().unwrap();
    println!("Streamed 71 scoped rows across a concurrent insert. Stopped at row 13 and committed after cursor cleanup.");
    Ok(())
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

// A raw query stays unnamed, so observing the session cannot evict a statement.
fn prepared_counts(tx: &mut pack_db::postgres::PgTransaction) -> (u64, u64) {
    let rows = tx
        .query(
            "SELECT count(*), coalesce(sum(generic_plans + custom_plans), 0)
         FROM pg_catalog.pg_prepared_statements WHERE NOT from_sql",
            &[],
            1,
        )
        .unwrap();
    let number = |index: usize| {
        std::str::from_utf8(rows[0][index].as_deref().unwrap())
            .unwrap()
            .parse()
            .unwrap()
    };
    (number(0), number(1))
}

// Track the backend and its prepared statements through successive checkouts.
fn pooled_stock(db: &Postgres<'_>, north: Id, south: Id) -> Result<(), BuildError> {
    let pool = db.with_pool(2, std::time::Duration::ZERO).unwrap();
    let cached = pool.with_pooled_statement_cache(2).unwrap();
    let identity = "SELECT pg_backend_pid(), current_setting('search_path')";
    let mut tx = cached.begin().unwrap();
    let original = tx.query(identity, &[], 1).unwrap();
    assert_eq!(tx.count_all(inventory(north)?).unwrap(), 70);
    tx.query("SELECT 1 AS n INTO TEMP TABLE stock_scratch", &[], 0)
        .unwrap();
    tx.query(
        "SELECT set_config('search_path', 'pg_catalog', false), pg_advisory_lock(42)",
        &[],
        1,
    )
    .unwrap();
    tx.commit().unwrap();
    assert_eq!(cached.pool_stats().unwrap().idle, 1);

    let mut tx = cached.begin().unwrap();
    assert_eq!(tx.query(identity, &[], 1).unwrap(), original);
    let clean = "SELECT to_regclass('pg_temp.stock_scratch') IS NULL AND NOT EXISTS
        (SELECT FROM pg_locks WHERE pid = pg_backend_pid() AND locktype = 'advisory')";
    assert_eq!(
        tx.query(clean, &[], 1).unwrap(),
        [vec![Some(b"t".to_vec())]]
    );
    assert_eq!(tx.count_all(inventory(south)?).unwrap(), 1);
    assert_eq!(prepared_counts(&mut tx), (1, 2));

    // Keep the second connection checked out until we finish examining the
    // first one. Identical SQL must start cold on a different backend.
    let mut peer = cached.begin().unwrap();
    assert_ne!(peer.query(identity, &[], 1).unwrap(), original);
    assert_eq!(peer.count_all(inventory(north)?).unwrap(), 70);
    assert_eq!(prepared_counts(&mut peer), (1, 1));
    tx.insert(item("trial", north, None)?).unwrap().unwrap();
    tx.rollback().unwrap();

    let mut tx = cached.begin().unwrap();
    assert_eq!(tx.count_all(inventory(north)?).unwrap(), 70);
    let row = tx
        .insert(item("trial", south, Some("D"))?)
        .unwrap()
        .unwrap();
    assert_eq!(row.depot, south);
    assert_eq!(row.aisle.unwrap().as_bytes(), b"D");
    assert_eq!(prepared_counts(&mut tx), (2, 5));
    tx.rollback().unwrap();

    // A clone without the opt-in must see a clean backend before its first query.
    let mut plain = pool.begin().unwrap();
    assert_eq!(plain.query(identity, &[], 1).unwrap(), original);
    assert_eq!(prepared_counts(&mut plain), (0, 0));
    plain.commit().unwrap();

    // A failed execution leaves its name uncertain. Full cleanup must clear
    // even the other successful statement before the next transaction.
    let mut tx = cached.begin().unwrap();
    assert_eq!(tx.count_all(inventory(south)?).unwrap(), 1);
    assert!(matches!(
        tx.insert(item("south", south, None)?),
        Err(WriteError::Field(FieldError {
            code: FieldCode::Constraint(ConstraintKind::Unique),
            ..
        }))
    ));
    tx.rollback().unwrap();
    let mut next = cached.begin().unwrap();
    assert_eq!(next.query(identity, &[], 1).unwrap(), original);
    assert_eq!(prepared_counts(&mut next), (0, 0));
    next.commit().unwrap();
    assert_eq!(peer.count_all(inventory(south)?).unwrap(), 1);
    assert_eq!(prepared_counts(&mut peer), (1, 2));
    peer.rollback().unwrap();
    println!("Reused SELECT and INSERT across checkouts, cleared session state and rolled back both trials.");
    Ok(())
}

// Rotate the order each round. Include checkout, query construction, two
// bound reads, commit and session reset in each sample.
fn measure_stock(db: &Postgres<'_>, north: Id, south: Id) -> Result<(), BuildError> {
    use std::time::{Duration, Instant};

    let pool = || db.with_pool(1, Duration::ZERO).unwrap();
    let clients = [
        ("unnamed", pool()),
        ("transaction", pool().with_statement_cache(2).unwrap()),
        ("pooled", pool().with_pooled_statement_cache(2).unwrap()),
    ];
    let mut samples = [Vec::new(), Vec::new(), Vec::new()];
    for round in 0..110 {
        for offset in 0..clients.len() {
            let i = (round + offset) % clients.len();
            let start = Instant::now();
            let mut tx = clients[i].1.begin().unwrap();
            assert_eq!(tx.count_all(inventory(north)?).unwrap(), 70);
            assert_eq!(tx.count_all(inventory(south)?).unwrap(), 1);
            tx.commit().unwrap();
            if round >= 10 {
                samples[i].push(start.elapsed());
            }
        }
    }
    // If a backend was replaced, do not report timings for a warm cache.
    let mut check = clients[2].1.begin().unwrap();
    assert_eq!(prepared_counts(&mut check), (1, 220));
    check.rollback().unwrap();
    for ((label, _), times) in clients.iter().zip(&mut samples) {
        times.sort_unstable();
        println!(
            "Cache {label} (100 transactions) p50={}us p95={}us",
            times[49].as_micros(),
            times[94].as_micros()
        );
    }
    Ok(())
}

fn import_stock(
    db: &Postgres<'_>,
    rows: Vec<Insert<Stock>>,
    north: Id,
    south: Id,
) -> Result<(), BuildError> {
    let cached = db.with_statement_cache(2).unwrap();
    let mut tx = cached.begin_at(Isolation::ReadCommitted).unwrap();
    assert_eq!(tx.insert_all(rows).unwrap(), 71);
    // Three bindings per row fit five records per full statement. Fourteen
    // batches share a shape and the last record needs its own statement.
    assert_eq!(prepared_counts(&mut tx), (2, 15));
    assert_eq!(tx.count_all(inventory(north)?).unwrap(), 70);
    assert_eq!(tx.count_all(inventory(south)?).unwrap(), 1);
    // The SELECT displaced the oldest INSERT and was bound to both depots.
    assert_eq!(prepared_counts(&mut tx), (2, 3));
    tx.commit().unwrap();
    println!(
        "PostgreSQL executed 15 batches using two prepared INSERTs and reused the depot count."
    );

    cached
        .sandbox(|tx| {
            assert_eq!(prepared_counts(tx), (0, 0));
            let duplicate = tx.savepoint(|scope| scope.insert(item("south", south, None)?));
            assert!(matches!(
                duplicate,
                Err(SavepointError::Operation(WriteError::Field(FieldError {
                    field: "sku",
                    code: FieldCode::Constraint(ConstraintKind::Unique),
                })))
            ));
            // The failed INSERT had already parsed. Reuse its slot after rollback.
            for (sku, aisle) in [("sample-a", Some("A")), ("sample-b", None)] {
                let row = tx.insert(item(sku, south, aisle)?)?.unwrap();
                assert_eq!(row.sku.as_bytes(), sku.as_bytes());
                assert_eq!(
                    row.aisle.as_ref().map(Text::as_bytes),
                    aisle.map(str::as_bytes)
                );
            }
            assert_eq!(prepared_counts(tx), (1, 2));
            Ok::<_, WriteError<pack_db::postgres::Error>>(())
        })
        .unwrap();
    Ok(())
}

fn exercise(db: &Postgres<'_>) -> Result<(), BuildError> {
    let north = Id::new(1).unwrap();
    let south = Id::new(2).unwrap();
    let first = Id::new(1).unwrap();
    let second = Id::new(2).unwrap();
    let ready = Stock::state()?.cast(b"ready").unwrap();

    let run = || ImportRun::insert()?.default_values();
    // The second default-only statement must undo the first on overflow.
    assert!(matches!(
        db.insert_all_returning(vec![run()?, run()?], PageLimit::new(1).unwrap()),
        Err(TransactionError::Rollback {
            operation: WriteError::Adapter(pack_db::postgres::Error::TooManyRows),
            ..
        })
    ));
    let original = db.insert(run()?).unwrap().unwrap();
    let more = db
        .insert_all_returning(vec![run()?, run()?], PageLimit::new(2).unwrap())
        .unwrap();
    assert_eq!(more.len(), 2);
    assert_ne!(more[0].id, more[1].id);
    assert!(more.iter().all(|r| r.id != original.id));
    assert_eq!(
        ImportRun::insert()?
            .set(ImportRun::id()?, &original.id)
            .err(),
        Some(BuildError::ReadOnly { column: "id" })
    );
    assert_eq!(
        Conflict::on(Stock::id()?).replace(Stock::sku()?).err(),
        Some(BuildError::ReadOnly { column: "sku" })
    );
    assert_eq!(
        Stock::update(Stock::depot()?, &north)?
            .set(Stock::ready_to_ship()?, &true)
            .err(),
        Some(BuildError::ReadOnly {
            column: "ready_to_ship"
        })
    );
    println!(
        "The database supplied three run IDs and start times. Protected writes failed before I/O."
    );
    assert_eq!(db.insert_all::<Stock>(vec![]).unwrap(), 0);
    let mut rows = Vec::new();
    for n in 1..=70 {
        rows.push(item(&format!("part-{n}"), north, None)?);
    }
    rows.push(item("south", south, Some("B"))?);
    import_stock(db, rows, north, south)?;
    pooled_stock(db, north, south)?;
    if std::env::args().nth(1).as_deref() == Some("--bench") {
        measure_stock(db, north, south)?;
    }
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
    aisle_pages(db, north)?;
    stream_stock(db, north)?;
    depot_runs(db)?;
    depot_shortlists(db, north, south)?;
    arrival_sample(db, north)?;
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
