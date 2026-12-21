//! Run scripts/showcase upserts against a fresh disposable PostgreSQL.
use pack_db::postgres::PgTransaction;
use pack_db::schema::{
    BigInt, Change, Column, IndexKey, IndexPredicate, Kind, Table, Text as SqlText,
};
use pack_db::validate::decimal;
use pack_db::{
    count_rows, model, BuildError, Conflict, Creation, Database, Decimal, Id, Insert, Migration,
    Order, PageLimit, PlanKind, Postgres, PostgresSchema, Select, Session, Text, TransactionError,
    WriteError, WriteSession,
};

model! {
    pub struct Price("prices") {
        pub id: Id,
        pub supplier: Id => "supplier_id",
        pub sku: Text(24),
        pub reference: Text(24),
        pub cents: i64,
        pub version: Id => "catalog_version",
        pub retired: Option<Id> => "retired_in",
    }
}

model! {
    pub struct SupplierRate("supplier_rates") {
        pub id: Id,
        pub supplier: Id => "supplier_id",
        #[validate(decimal(18, 18))]
        pub rate: Decimal,
        #[validate(decimal(7, 4))]
        pub discount: Option<Decimal>,
    }
}

model! {
    pub struct Bid("bids") {
        pub id: Id,
        #[insert_only]
        pub supplier: Id => "supplier_id",
        pub code: Text(24) => "sku",
        pub cents: i64,
        pub version: Id,
        pub retired: Option<Id> => "retired_in",
        pub label: Option<Text>(24),
    }
}

fn bid_migration() -> Migration {
    let bids = Table::new("bids")
        .add("id", Kind::Identity)
        .add("supplier_id", BigInt::new().positive())
        .add("sku", SqlText::new().printable(24))
        .add("cents", BigInt::new().positive())
        .add("version", BigInt::new().positive())
        .column(Column::new("retired_in", BigInt::new().positive()).nullable())
        .column(Column::new("label", SqlText::new().printable(24)).nullable());
    Migration::schema(
        4,
        "bids",
        PostgresSchema,
        &[
            Change::CreateTable(bids),
            Change::ExpressionIndex {
                name: "active_bid",
                table: "bids",
                keys: &[IndexKey::Column("supplier_id"), IndexKey::Lower("sku")],
                unique: true,
                predicate: Some(IndexPredicate::IsNull("retired_in")),
            },
        ],
    )
    .unwrap()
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
    let versions = Migration::schema(
        2,
        "catalog_versions",
        PostgresSchema,
        &[Change::AddColumn(
            "prices",
            Column::new("catalog_version", BigInt::new().positive().default_value(1)),
        )],
    )
    .unwrap();
    let rates = Table::new("supplier_rates")
        .add("id", Kind::Identity)
        .add("supplier_id", BigInt::new().positive())
        .add("rate", Kind::Decimal)
        .column(
            Column::new(
                "discount",
                Kind::FixedDecimal {
                    precision: 7,
                    scale: 4,
                },
            )
            .nullable(),
        );
    let add_rates = Migration::schema(
        3,
        "supplier_rates",
        PostgresSchema,
        &[Change::CreateTable(rates)],
    )
    .unwrap();
    db.migrate(&[migration, versions, add_rates, bid_migration()])
        .unwrap();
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

fn wait_for_writer(first: &mut PgTransaction) {
    use std::time::{Duration, Instant};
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
}

// Hold one uncommitted insertion until PostgreSQL confirms another session
// is waiting on this transaction. No timing assumption decides the winner.
fn concurrent_quote(db: &Postgres<'_>, supplier: Id, commit: bool) -> Result<(), BuildError> {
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
    wait_for_writer(&mut first);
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

fn catalog(supplier: Id) -> Result<Select<Price>, BuildError> {
    let mut page = Price::select(PageLimit::new(2).unwrap())?;
    page.eq(&Price::supplier()?, &supplier)?
        .order_by(&Price::cents()?, Order::Asc)?
        .order_by(&Price::id()?, Order::Asc)?;
    Ok(page)
}

// Compare a projected catalog plan across parameter values without reading
// any prices. The server receives the same placeholders on both connections.
fn inspect_catalog(db: &Postgres<'_>) -> Result<(), BuildError> {
    let offer = |supplier, sku: &[u8]| {
        let mut page = catalog(supplier)?;
        page.eq(&Price::sku()?, &Text::parse(sku, 24).unwrap())?;
        page.project((Price::id()?, Price::cents()?))
    };
    let plan = db.explain(offer(Id::new(1).unwrap(), b"bolt")?).unwrap();
    assert_eq!(plan.kind, PlanKind::Limit);
    assert!(plan
        .nodes()
        .any(|node| node.relation.as_deref() == Some("prices")));

    let mut tx = db.begin().unwrap();
    let other = tx
        .explain(offer(Id::new(2).unwrap(), b"private'; $1")?)
        .unwrap();
    assert_eq!(plan, other);
    assert_eq!(tx.count(catalog(Id::new(1).unwrap())?).unwrap(), 2);
    tx.commit().unwrap();
    println!(
        "Catalog plan root {:?}, estimated row count {}. Changing supplier and SKU kept the generic plan.",
        plan.kind, plan.rows
    );
    Ok(())
}

fn report(db: &Postgres<'_>) -> Result<(), BuildError> {
    let first = Id::new(1).unwrap();
    let page = db
        .pluck(
            catalog(first)?,
            (Price::sku()?, Price::cents()?, Price::retired()?.optional()),
        )
        .unwrap();
    assert_eq!(
        page,
        [
            (Text::parse(b"nut", 24).unwrap(), 50, None),
            (Text::parse(b"bolt", 24).unwrap(), 80, Some(first)),
        ]
    );
    assert_eq!(db.pick(catalog(first)?, Price::cents()?).unwrap(), Some(50));

    let (subtotal, average) = db
        .aggregate(
            catalog(first)?,
            (Price::cents()?.sum(), Price::cents()?.avg()),
        )
        .unwrap();
    assert_eq!(subtotal, Some(130));
    assert_eq!(average.unwrap().as_str(), "65.0000000000000000");

    let totals = db
        .aggregate_all(
            catalog(first)?,
            (
                Price::cents()?.min(),
                Price::cents()?.max(),
                Price::cents()?.sum(),
                Price::sku()?.count_distinct(),
                Price::retired()?.count(),
            ),
        )
        .unwrap();
    assert_eq!(totals, (Some(50), Some(125), Some(255), 2, 1));
    let mut active = catalog(first)?;
    active.is_null(&Price::retired()?)?;
    assert_eq!(
        db.aggregate_all(active, (Price::cents()?.sum(), Price::retired()?.max()))
            .unwrap(),
        (Some(175), None)
    );
    println!("The first two prices total 130 cents. All three total 255, including 80 archived.");

    let other = Id::new(5).unwrap();
    let mut tx = db.begin().unwrap();
    for sku in ["large", "larger"] {
        tx.insert(price(other, sku, sku, i64::MAX)?)
            .unwrap()
            .unwrap();
    }
    assert_eq!(
        tx.aggregate_all(catalog(other)?, Price::cents()?.sum())
            .unwrap(),
        Some(2 * i128::from(i64::MAX))
    );
    tx.rollback().unwrap();
    assert_eq!(
        db.aggregate_all(
            catalog(other)?,
            (
                Price::id()?.count(),
                Price::cents()?.sum(),
                Price::cents()?.avg()
            )
        )
        .unwrap(),
        (0, None, None)
    );
    println!("Two maximum bigint prices summed exactly inside a transaction. Rollback left an empty catalog.");
    Ok(())
}

// The limit counts groups, even when a winning supplier has more prices than the limit.
fn top_suppliers(db: &Postgres<'_>) -> Result<(), BuildError> {
    let first = Id::new(1).unwrap();
    let second = Id::new(2).unwrap();
    let two = PageLimit::new(2).unwrap();
    let mut scope = Price::select(two)?;
    scope.where_in(
        &Price::supplier()?,
        &[first, second, Id::new(3).unwrap(), Id::new(4).unwrap()],
    )?;
    let mut leaders = scope.group_by(Price::supplier()?)?;
    leaders
        .having(Price::cents()?.sum().gte(&200))?
        .having(Price::cents()?.avg().gt(&Decimal::parse(b"84.5").unwrap()))?
        .order_by(Price::cents()?.sum(), Order::Desc)?;
    let rows = db
        .grouped(leaders, (count_rows(), Price::cents()?.sum()))
        .unwrap();
    assert_eq!(
        rows,
        [
            (first, (3, Some(255))),
            (Id::new(4).unwrap(), (1, Some(250)))
        ]
    );

    println!("The top two suppliers total 255 and 250 cents.");
    Ok(())
}

fn archive_totals(db: &Postgres<'_>) -> Result<(), BuildError> {
    let first = Id::new(1).unwrap();
    let mut scope = Price::select(PageLimit::new(2).unwrap())?;
    scope.eq(&Price::supplier()?, &first)?;
    let archives = scope.group_by(Price::retired()?.optional())?;
    let rows = db
        .grouped(
            archives,
            (
                count_rows(),
                Price::retired()?.count(),
                Price::cents()?.sum(),
            ),
        )
        .unwrap();
    assert_eq!(
        rows,
        [(Some(first), (1, 1, Some(80))), (None, (2, 0, Some(175)))]
    );
    println!("Supplier 1 has two active prices and one archived price.");
    Ok(())
}

fn price_windows(db: &Postgres<'_>) -> Result<(), BuildError> {
    use pack_db::{FrameBound::*, FrameExclusion, FrameMode, Window};

    let first = Id::new(1).unwrap();
    let second = Id::new(2).unwrap();
    let mut tx = db.begin().unwrap();
    tx.insert(price(first, "tie", "tie", 50)?).unwrap().unwrap();
    tx.insert(price(second, "next", "next", 175)?)
        .unwrap()
        .unwrap();

    let supplier = Price::supplier()?;
    let cents = Price::cents()?;
    let id = Price::id()?;
    let peers = Window::new()
        .partition_by(supplier)?
        .order_by(cents, Order::Asc)?;
    let group = peers
        .clone()
        .frame(FrameMode::Groups, CurrentRow, CurrentRow)?;
    let sequence = peers.clone().order_by(id, Order::Asc)?;
    let pair = sequence
        .clone()
        .frame(FrameMode::Rows, CurrentRow, Following(1))?;
    let previous = sequence.frame(FrameMode::Rows, Preceding(1), Preceding(1))?;

    let mut active = Price::select(PageLimit::new(4).unwrap())?;
    active
        .where_in(&supplier, &[first, second])?
        .is_null(&Price::retired()?)?
        .order_by(&supplier, Order::Asc)?
        .order_by(&cents, Order::Asc)?
        .order_by(&id, Order::Asc)?;
    let report = active.window(
        (supplier, cents),
        (
            pair.row_number(),
            peers.rank(),
            peers.dense_rank(),
            group.over(cents.sum()),
            pair.over(cents.sum()),
            previous.over(cents.sum()),
        ),
    )?;
    let rows = tx.all(report).unwrap();
    // The fifth price contributes to the fourth frame before LIMIT applies.
    assert_eq!(
        rows,
        [
            ((first, 50), (1, 1, 1, Some(100), Some(100), None)),
            ((first, 50), (2, 1, 1, Some(100), Some(175), Some(50))),
            ((first, 125), (3, 3, 2, Some(125), Some(125), Some(50))),
            ((second, 150), (1, 1, 1, Some(150), Some(325), None)),
        ]
    );

    // Compare each offer with nearby prices in the same catalog, including
    // archived offers. The two prices at 50 are peers. The one at 80 is
    // exactly 30 cents away, so it belongs to both of their distance frames.
    let nearby = Window::new().partition_by(supplier)?.range_by(
        cents,
        Order::Asc,
        Preceding(30),
        Following(30),
    )?;
    let history = peers.order_by(id, Order::Asc)?.frame(
        FrameMode::Rows,
        UnboundedPreceding,
        UnboundedFollowing,
    )?;
    let missing = Id::new(9).unwrap();
    let mut offers = Price::select(PageLimit::new(6).unwrap())?;
    offers
        .where_in(&supplier, &[first, second])?
        .order_by(&supplier, Order::Asc)?
        .order_by(&cents, Order::Asc)?
        .order_by(&id, Order::Asc)?;
    let report = offers.window(
        cents,
        (
            history.lag_by(Price::retired()?, 1, Some(&missing))?,
            history.lead(cents),
            history.nth_value(cents, 2)?,
            nearby
                .clone()
                .exclude(FrameExclusion::Ties)
                .over(cents.sum()),
            nearby
                .clone()
                .exclude(FrameExclusion::Group)
                .over(count_rows()),
            nearby.exclude(FrameExclusion::CurrentRow).over(cents.sum()),
        ),
    )?;
    // Only a missing predecessor gets the fallback. An active predecessor
    // has a SQL NULL retirement version and stays None.
    assert_eq!(
        tx.all(report).unwrap(),
        [
            (
                50,
                (Some(missing), Some(50), Some(50), Some(130), 1, Some(130))
            ),
            (50, (None, Some(80), Some(50), Some(130), 1, Some(130))),
            (80, (None, Some(125), Some(50), Some(180), 2, Some(100))),
            (125, (Some(first), None, Some(50), Some(125), 0, None)),
            (
                150,
                (Some(missing), Some(175), Some(175), Some(325), 1, Some(175))
            ),
            (175, (None, None, Some(175), Some(325), 1, Some(150))),
        ]
    );
    println!("Compared six prices within 30 cents. Tied offers, empty frames and missing neighbors stayed distinct.");
    tx.rollback().unwrap();
    println!(
        "Tied prices shared rank. Moving sums crossed the page boundary and reset per supplier."
    );
    Ok(())
}

fn tied_totals(db: &Postgres<'_>) -> Result<(), BuildError> {
    let first = Id::new(1).unwrap();
    let second = Id::new(2).unwrap();
    let two = PageLimit::new(2).unwrap();
    let mut tx = db.begin().unwrap();
    tx.insert(price(second, "nut", "added", 25)?)
        .unwrap()
        .unwrap();
    let mut scope = Price::select(two)?;
    scope
        .where_in(&Price::supplier()?, &[first, second])?
        .is_null(&Price::retired()?)?;
    let mut groups = scope.group_by(Price::supplier()?)?;
    groups
        .having(count_rows().gte(&2))?
        .order_by(Price::cents()?.sum(), Order::Desc)?;
    let rows = tx.grouped(groups, Price::cents()?.sum()).unwrap();
    assert_eq!(rows, [(first, Some(175)), (second, Some(175))]);
    tx.rollback().unwrap();

    println!("Equal active totals broke ties by supplier ID.");
    Ok(())
}

fn repeated_quotes(db: &Postgres<'_>) -> Result<(), BuildError> {
    let prices = Price::select(PageLimit::new(2).unwrap())?;
    let mut groups = prices.group_by((Price::supplier()?, Price::sku()?))?;
    groups.having(count_rows().gt(&2))?;
    assert!(db.grouped(groups, count_rows()).unwrap().is_empty());
    println!("No supplier has three quotes for the same SKU.");
    Ok(())
}

fn cheapest_quotes(db: &Postgres<'_>) -> Result<(), BuildError> {
    let two = PageLimit::new(2).unwrap();
    let first = Id::new(1).unwrap();
    let bolt = Text::parse(b"bolt", 24).unwrap();
    let gear = Text::parse(b"gear", 24).unwrap();

    let skus = db
        .pluck(Price::select(two)?.distinct(), Price::sku()?)
        .unwrap();
    assert_eq!(skus, [bolt.clone(), gear.clone()]);

    let mut quotes = Price::select(two)?;
    quotes
        .is_null(&Price::retired()?)?
        .order_by(&Price::sku()?, Order::Asc)?
        .order_by(&Price::cents()?, Order::Asc)?
        .order_by(&Price::id()?, Order::Asc)?;
    let cheapest = db
        .pluck(
            quotes.distinct_on(Price::sku()?)?,
            (Price::sku()?, Price::supplier()?, Price::cents()?),
        )
        .unwrap();
    assert_eq!(
        cheapest,
        [(bolt, first, 125), (gear, Id::new(3).unwrap(), 200)]
    );
    println!("The first page shows the best active price for bolt at 125 and gear at 200. The archived bolt quote was excluded.");

    Ok(())
}

fn cheapest_by_archive(db: &Postgres<'_>) -> Result<(), BuildError> {
    let first = Id::new(1).unwrap();
    let two = PageLimit::new(2).unwrap();
    let mut tx = db.begin().unwrap();
    let retired = tx
        .pluck(Price::select(two)?.distinct(), Price::retired()?.optional())
        .unwrap();
    assert_eq!(retired, [Some(first), None]);
    let mut quotes = Price::select(two)?;
    quotes
        .eq(&Price::supplier()?, &first)?
        .order_by(&Price::retired()?, Order::Asc)?
        .order_by(&Price::cents()?, Order::Asc)?
        .order_by(&Price::id()?, Order::Asc)?;
    let winners = tx
        .pluck(
            quotes.distinct_on(Price::retired()?.optional())?,
            Price::cents()?,
        )
        .unwrap();
    assert_eq!(winners, [80, 50]);
    tx.rollback().unwrap();
    Ok(())
}

// Suppliers can deliver older catalog snapshots after a newer one.
fn versioned_quotes(db: &Postgres<'_>) -> Result<(), BuildError> {
    let supplier = Id::new(5).unwrap();
    let incoming = |sku: &str, reference: &str, cents, version| {
        let policy = current()?
            .replace(Price::cents()?)?
            .if_newer(Price::version()?)?;
        price(supplier, sku, reference, cents)?
            .set(Price::version()?, &Id::new(version).unwrap())?
            .on_conflict(policy)
    };
    let original = db
        .insert(incoming("wire", "first", 80, 2)?)
        .unwrap()
        .unwrap();
    // Version 3 beats the visible version 2. The database must compare it
    // against version 4 after the competing writer commits.
    let mut first = db.begin().unwrap();
    let saved = first
        .insert(incoming("wire", "second", 90, 4)?)
        .unwrap()
        .unwrap();
    let delayed = incoming("wire", "delayed", 1, 3)?;
    let waiting = std::thread::spawn(move || {
        let db = Postgres::new(5432, "pack", "postgres").unwrap();
        db.insert(delayed).unwrap()
    });
    wait_for_writer(&mut first);
    first.commit().unwrap();
    assert!(waiting.join().unwrap().is_none());
    assert_eq!(saved.id, original.id);
    assert_eq!(saved.reference, original.reference);
    assert_eq!((saved.version.get(), saved.cents), (4, 90));
    for version in [4, 3] {
        assert!(db
            .insert(incoming("wire", "retry", 1, version)?)
            .unwrap()
            .is_none());
    }

    let count = db
        .insert_all(vec![
            incoming("wire", "late", 2, 1)?,
            incoming("washer", "new", 30, 3)?,
        ])
        .unwrap();
    assert_eq!(count, 1);
    let updated = db
        .insert_all_returning(
            vec![
                incoming("wire", "duplicate", 3, 4)?,
                incoming("washer", "latest", 40, 4)?,
            ],
            PageLimit::new(1).unwrap(),
        )
        .unwrap();
    assert_eq!(updated.len(), 1);
    assert_eq!(updated[0].sku.as_bytes(), b"washer");
    assert_eq!((updated[0].version.get(), updated[0].cents), (4, 40));
    println!("Stale and repeated quotes were skipped. Only the newer washer price was returned.");
    Ok(())
}

// Rates differ by two units in the eighteenth decimal place.
fn supplier_rates(db: &Postgres<'_>) -> Result<(), BuildError> {
    let supplier = Id::new(1).unwrap();
    let rate = SupplierRate::rate()?;
    let low = rate.cast(b"0.923456789012345678").unwrap();
    let high = rate.cast(b"0.923456789012345680").unwrap();
    for value in [&low, &high] {
        let insert = SupplierRate::insert()?
            .set(SupplierRate::supplier()?, &supplier)?
            .set(rate, value)?
            .set_null(SupplierRate::discount()?)?;
        let saved = db.insert(insert).unwrap().unwrap();
        assert_eq!(saved.rate.as_str(), value.as_str());
        assert!(saved.discount.is_none());
    }
    let two = PageLimit::new(2).unwrap();
    let mut query = SupplierRate::select(two)?;
    query.eq(&rate, &high)?;
    let latest = db.optional(query).unwrap().unwrap();
    assert!(SupplierRate::discount()?.cast(b"0.01001").is_err());
    let edit = latest
        .edit(SupplierRate::id()?)?
        .set(rate, &rate.cast(b"0.92345678901234568").unwrap())?
        .set(SupplierRate::discount()?, &Decimal::parse(b"0.01").unwrap())?;
    assert!(!edit.changed(&rate));
    let saved = db.update(edit.into_update().unwrap()).unwrap().unwrap();
    assert_eq!(saved.discount.unwrap().as_str(), "0.0100");
    let mut report = SupplierRate::select(two)?.group_by(SupplierRate::supplier()?)?;
    report.having(rate.avg().gt(&low))?;
    let rows = db
        .grouped(report, (rate.min(), rate.max(), rate.sum(), rate.avg()))
        .unwrap();
    assert_eq!(
        rows,
        [(
            supplier,
            (
                Some(low),
                Some(high),
                Decimal::parse(b"1.846913578024691358"),
                Decimal::parse(b"0.923456789012345679")
            )
        )]
    );
    println!("Exact supplier rates survived insert, edit, filtering and grouped calculations.");
    Ok(())
}

fn active_bid() -> Result<Conflict<Bid>, BuildError> {
    Conflict::on(Bid::supplier()?)
        .and_lower(Bid::code()?)?
        .where_null(Bid::retired()?)
}

fn better_bid() -> Result<Conflict<Bid>, BuildError> {
    active_bid()?
        .if_newer(Bid::version()?)?
        .replace_if_lower(Bid::cents()?)
}

fn bid(supplier: i64, code: &str, cents: i64, version: i64) -> Result<Insert<Bid>, BuildError> {
    Bid::insert()?
        .set(Bid::supplier()?, &Id::new(supplier).unwrap())?
        .set(Bid::code()?, &Bid::code()?.cast(code.as_bytes()).unwrap())?
        .set(Bid::cents()?, &cents)?
        .set(Bid::version()?, &Id::new(version).unwrap())
}

fn competing_bids(db: &Postgres<'_>) -> Result<(), BuildError> {
    let history = bid(1, "O'Ring", 45, 1)?.set(Bid::retired()?, &Id::new(1).unwrap())?;
    db.insert(history).unwrap().unwrap();
    let offer = |supplier, code: &str, cents, version| {
        bid(supplier, code, cents, version)?.on_conflict(better_bid()?)
    };
    let original = db.insert(offer(1, "O'Ring", 100, 2)?).unwrap().unwrap();
    // A lower stale price and a newer higher price must both lose.
    assert!(db.insert(offer(1, "o'ring", 50, 1)?).unwrap().is_none());
    assert_eq!(
        db.insert_all(vec![
            offer(1, "O'RING", 110, 4)?,
            offer(2, "o'ring", 75, 1)?
        ])
        .unwrap(),
        1
    );
    let winners = db
        .insert_all_returning(
            vec![offer(1, "o'ring", 80, 3)?, offer(2, "O'RING", 75, 2)?],
            PageLimit::new(1).unwrap(),
        )
        .unwrap();
    assert_eq!(winners.len(), 1);
    assert_eq!(winners[0].id, original.id);
    assert_eq!(winners[0].code.as_bytes(), b"O'Ring");
    assert_eq!((winners[0].cents, winners[0].version.get()), (80, 3));

    let proposal = || bid(1, "o'RING", 60, 5)?.set_null(Bid::retired()?);
    for result in [
        db.find_or_create(proposal()?, active_bid()?),
        db.create_or_find(proposal()?, active_bid()?),
    ] {
        assert!(
            matches!(result,Ok(Creation::Found(row)) if row.id == original.id && row.cents == 80)
        );
    }
    let duplicate = vec![
        offer(1, "o'ring", 70, 4)?,
        offer(1, "bolt", 60, 1)?,
        offer(1, "nut", 50, 1)?,
        offer(1, "washer", 40, 1)?,
        offer(1, "O'RING", 30, 5)?,
    ];
    assert_eq!(
        db.insert_all(duplicate),
        Err(TransactionError::Operation(WriteError::Build(
            BuildError::DuplicateConflictKey { row: 4 }
        )))
    );
    println!(
        "Only the newer, cheaper bid won. Both lookups found the original spelling and supplier."
    );

    // A repeated label, including two NULLs, should cause no write.
    let relabel = |label: Option<&[u8]>| {
        let proposal = proposal()?;
        let field = Bid::label()?;
        let row = match label {
            Some(bytes) => proposal.set(field, &field.cast(bytes).unwrap())?,
            None => proposal.set_null(field)?,
        };
        row.on_conflict(active_bid()?.replace_if_changed(field)?)
    };
    for (label, changed) in [
        (None, false),
        (Some(b"best".as_slice()), true),
        (Some(b"best".as_slice()), false),
        (None, true),
    ] {
        let saved = db.insert(relabel(label)?).unwrap();
        assert_eq!(saved.is_some(), changed);
        if let Some(row) = saved {
            assert_eq!(row.label.as_ref().map(Text::as_bytes), label);
            assert_eq!((row.cents, row.version.get()), (80, 3));
        }
    }
    Ok(())
}

fn main() {
    let db = Postgres::new(5432, "pack", "postgres").unwrap();
    install(&db);
    exercise(&db).unwrap();
    resolve_existing(&db).unwrap();
    report(&db).unwrap();
    inspect_catalog(&db).unwrap();
    concurrent_quote(&db, Id::new(3).unwrap(), true).unwrap();
    concurrent_quote(&db, Id::new(4).unwrap(), false).unwrap();
    top_suppliers(&db).unwrap();
    archive_totals(&db).unwrap();
    tied_totals(&db).unwrap();
    price_windows(&db).unwrap();
    repeated_quotes(&db).unwrap();
    cheapest_quotes(&db).unwrap();
    cheapest_by_archive(&db).unwrap();
    versioned_quotes(&db).unwrap();
    supplier_rates(&db).unwrap();
    competing_bids(&db).unwrap();
}
