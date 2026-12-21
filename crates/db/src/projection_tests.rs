use super::*;

model! {
    struct Quote("quotes") {
        id: Id,
        label: Text(4) => "sku",
        price: i64,
        retired: Option<Id> => "retired_in",
    }
}

struct Reader {
    dialect: Dialect,
    reply: Result<RawRows, ()>,
    sql: String,
    bindings: Vec<Vec<u8>>,
    cap: usize,
}

fn reader(rows: RawRows) -> Reader {
    Reader {
        dialect: Dialect::Postgres,
        reply: Ok(rows),
        sql: String::new(),
        bindings: Vec::new(),
        cap: 0,
    }
}

impl Session for Reader {
    type Error = ();
    fn dialect(&self) -> Dialect {
        self.dialect
    }
    fn query(&mut self, _: &'static str, _: &[&[u8]], _: usize) -> Result<RawRows, ()> {
        unreachable!()
    }
    fn select(&mut self, sql: &str, params: &[&[u8]], cap: usize) -> Result<RawRows, ()> {
        self.sql = sql.to_owned();
        self.bindings = params.iter().map(|p| p.to_vec()).collect();
        self.cap = cap;
        std::mem::replace(&mut self.reply, Ok(vec![]))
    }
    fn commit(self) -> Result<(), ()> {
        unreachable!()
    }
    fn rollback(self) -> Result<(), ()> {
        unreachable!()
    }
}

impl StreamingSession for Reader {
    fn stream_select<B>(
        &mut self,
        sql: &str,
        params: &[&[u8]],
        size: PageLimit,
        mut visit: impl FnMut(RawRow) -> std::ops::ControlFlow<B>,
    ) -> Result<std::ops::ControlFlow<B>, ()> {
        let rows = self.select(sql, params, size.get() as usize)?;
        Ok(rows.into_iter().try_for_each(&mut visit))
    }
}

#[test]
fn streaming_keeps_scope_and_reports_the_absolute_failing_row() -> Result<(), BuildError> {
    use std::ops::ControlFlow::Continue;
    let mut session = reader(vec![
        vec![val("1"), val("one")],
        vec![val("2"), val("two")],
        vec![val("3"), val("too long")],
        vec![val("4"), val("four")],
    ]);
    let mut seen = Vec::new();
    let result = session.stream_fields(page(), (Quote::id()?, Quote::label()?), |(id, _)| {
        seen.push(id.get());
        Continue::<()>(())
    });
    assert!(matches!(
        result,
        Err(FetchError::Decode {
            row: 2,
            error: RowError::Invalid { column: 1, .. }
        })
    ));
    assert_eq!(seen, [1, 2]);
    assert_eq!(session.cap, 2);
    assert_eq!(
        session.sql,
        r#"SELECT "id", "sku" FROM "public"."quotes" WHERE "sku" = $1 ORDER BY "id" DESC"#
    );
    assert_eq!(session.bindings, [b"x'$1"]);
    Ok(())
}

fn page() -> Select<Quote> {
    let mut q = Quote::select(PageLimit::new(2).unwrap()).unwrap();
    q.eq(&Quote::label().unwrap(), &Text::parse(b"x'$1", 4).unwrap())
        .unwrap()
        .order_by(&Quote::id().unwrap(), Order::Desc)
        .unwrap();
    q
}
fn val(s: &str) -> Option<Vec<u8>> {
    Some(s.as_bytes().to_vec())
}

model! {
    struct Offer("catalog", "offers") {
        code: Text(12),
        last: Option<Id>,
    }
}

#[test]
fn shared_ctes_render_once_before_dependent_filters_and_final_order() -> Result<(), BuildError> {
    let one = PageLimit::new(1).unwrap();
    let id = Quote::id()?;
    let cost = Quote::price()?;
    let quotes = page().project((id, cost))?.cte("quotes")?;
    let mut priced = quotes.project((id, cost), one)?;
    priced.filter(cost.gt(&5))?;
    let high = priced.cte("high")?;
    let mut first = high.project(id, one)?;
    first.filter(cost.lt(&10))?;
    let mut second = quotes.project(id, one)?;
    second.filter(cost.eq(&2))?;
    let mut both = first.union_all(second, PageLimit::new(2).unwrap())?;
    both.order_by(&id, Order::Desc)?;
    let mut r = reader(vec![vec![val("9")], vec![val("4")]]);
    assert_eq!(
        r.all(both).unwrap(),
        [Id::new(9).unwrap(), Id::new(4).unwrap()]
    );
    assert_eq!(
        r.sql,
        concat!(
            r#"SELECT * FROM (WITH "quotes" AS (SELECT "id", "price" FROM "public"."quotes" WHERE "sku" = $1 ORDER BY "id" DESC LIMIT $2), "#,
            r#""high" AS (SELECT "id", "price" FROM "quotes" WHERE "price" > $3 LIMIT $4) "#,
            r#"SELECT * FROM ((SELECT "id" FROM "high" WHERE "price" < $5 LIMIT $6) UNION ALL "#,
            r#"(SELECT "id" FROM "quotes" WHERE "price" = $7 LIMIT $8)) AS combined) AS result ORDER BY "id" DESC LIMIT $9"#
        )
    );
    let actual: Vec<_> = r.bindings.iter().map(Vec::as_slice).collect();
    assert_eq!(
        actual,
        [
            b"x'$1".as_slice(),
            b"2",
            b"5",
            b"1",
            b"10",
            b"1",
            b"2",
            b"1",
            b"2"
        ]
    );
    Ok(())
}

#[test]
fn cte_references_validate_scope_and_definition_identity() -> Result<(), BuildError> {
    let one = PageLimit::new(1).unwrap();
    let id = Quote::id()?;
    assert_eq!(
        page().project(id)?.cte("bad name").err(),
        Some(BuildError::InvalidIdentifier)
    );
    let defined = page().project(id)?.cte("recent")?;
    let other = page().project(id)?.cte("recent")?;
    assert_eq!(
        defined.project(Quote::price()?, one).err(),
        Some(BuildError::UnknownColumn)
    );
    let mut ids = defined.project(id, one)?;
    assert_eq!(
        ids.filter(Quote::price()?.lt(&3)).err(),
        Some(BuildError::UnknownColumn)
    );
    // An inner query can use its own price, but the outer page exports only id.
    let price = Quote::price()?;
    assert_eq!(
        ids.filter(price.eq_outer(price).exists()?).err(),
        Some(BuildError::UnknownColumn)
    );
    ids.filter(id.eq_outer(id).and(price.gt(&0))?.exists()?)?;
    assert_eq!(
        ids.union(other.project(id, one)?, one).err(),
        Some(BuildError::DuplicateCte)
    );
    assert_eq!(
        defined.project(id, one)?.cte("recent").err(),
        Some(BuildError::DuplicateCte)
    );
    Ok(())
}

#[test]
fn reused_cte_charges_its_bindings_once() -> Result<(), BuildError> {
    let one = PageLimit::new(1).unwrap();
    let id = Quote::id()?;
    let mut query = Quote::select(one)?;
    query.where_in(&id, &[Id::new(1).unwrap(); 12])?;
    let prices = query.project(id)?.cte("prices")?;
    let mut right = prices.project(id, one)?;
    right.filter(id.is_in(&[Id::new(2).unwrap()])?)?;
    assert_eq!(
        prices.project(id, one)?.union_all(right, one).err(),
        Some(BuildError::TooManyBindings)
    );
    let mut r = reader(vec![]);
    r.all(
        prices
            .project(id, one)?
            .union(prices.project(id, one)?, one)?,
    )
    .unwrap();
    assert_eq!(r.bindings.len(), 16);
    assert!(r.sql.ends_with("LIMIT $16"));
    Ok(())
}

#[test]
fn compound_pages_keep_local_order_and_number_limits_left_to_right() -> Result<(), BuildError> {
    let limit = PageLimit::new(3).unwrap();
    let mut right = Offer::select(limit)?;
    right.filter(Offer::last()?.is_null())?;
    let mut combined = page()
        .project((Quote::label()?, Quote::retired()?.optional()))?
        .union_all(
            right.project((Offer::code()?, Offer::last()?.optional()))?,
            limit,
        )?;
    assert_eq!(
        combined.order_by(&Quote::price()?, Order::Asc).err(),
        Some(BuildError::UnknownColumn)
    );
    combined.order_by(&Quote::label()?, Order::Desc)?;
    let mut r = reader(vec![vec![val("longer"), None], vec![val("bolt"), val("3")]]);
    let rows = r.all(combined).unwrap();
    assert_eq!(rows[0].0.as_bytes(), b"longer");
    assert_eq!(rows[0].1, None);
    assert_eq!(rows[1].1, Id::new(3));
    assert_eq!(
        r.sql,
        concat!(
            r#"SELECT * FROM ((SELECT "sku", "retired_in" FROM "public"."quotes" WHERE "sku" = $1 ORDER BY "id" DESC LIMIT $2) "#,
            r#"UNION ALL (SELECT "code", "last" FROM "catalog"."offers" WHERE "last" IS NULL LIMIT $3)) AS combined "#,
            r#"ORDER BY "sku" DESC LIMIT $4"#
        )
    );
    assert_eq!(
        r.bindings,
        [
            b"x'$1".to_vec(),
            b"2".to_vec(),
            b"3".to_vec(),
            b"3".to_vec()
        ]
    );
    assert_eq!(r.cap, 3);
    Ok(())
}

#[test]
fn set_queries_validate_whole_rows_and_reject_invalid_pages() -> Result<(), BuildError> {
    let one = PageLimit::new(1).unwrap();
    let make = || {
        let left = page().project((Quote::label()?, Quote::retired()?.optional()))?;
        let last = Offer::last()?.validate_with(|id| {
            if id.get() > 5 {
                Ok(())
            } else {
                Err(FieldCode::InvalidValue)
            }
        });
        let right = Offer::select(one)?.project((Offer::code()?, last.optional()))?;
        left.union(right, one)
    };
    // Only Offer accepts the label. Only Quote accepts the ID.
    let mut r = reader(vec![vec![val("longer"), val("3")]]);
    assert!(matches!(
        r.all(make()?),
        Err(FetchError::Decode { row: 0, .. })
    ));
    r.reply = Ok(vec![vec![], vec![]]);
    assert_eq!(
        r.all(make()?),
        Err(FetchError::TooManyRows {
            limit: 1,
            actual: 2
        })
    );
    let mut other = reader(vec![]);
    other.dialect = Dialect::Sqlite;
    assert_eq!(
        other.all(make()?),
        Err(FetchError::Build(BuildError::UnsupportedDialect))
    );
    assert!(other.sql.is_empty());
    assert_eq!(
        page().project(Quote::retired()?).err(),
        Some(BuildError::ProjectionNullability {
            column: "retired_in"
        })
    );
    Ok(())
}

#[test]
fn set_queries_budget_filters_and_limits_across_the_tree() -> Result<(), BuildError> {
    let one = PageLimit::new(1).unwrap();
    let mut r = reader(vec![]);
    let mut filled = Quote::select(one)?;
    for _ in 0..64 {
        filled.filter(Quote::retired()?.is_null())?;
    }
    let pair = filled
        .project(Quote::id()?)?
        .except(Quote::select(one)?.project(Quote::id()?)?, one)?;
    assert_eq!(
        pair.union(page().project(Quote::id()?)?, one).err(),
        Some(BuildError::TooManyFilters)
    );
    let full = |count: usize| {
        let mut q = Quote::select(one)?;
        q.where_in(&Quote::id()?, &vec![Id::new(1).unwrap(); count])?;
        q.project(Quote::id()?)
    };
    assert_eq!(
        full(13)?.union(full(1)?, one).err(),
        Some(BuildError::TooManyBindings)
    );
    r.all(full(12)?.union(full(1)?, one)?).unwrap();
    assert!(r.sql.ends_with("LIMIT $15)) AS combined LIMIT $16"));
    assert_eq!(r.bindings.len(), 16);
    Ok(())
}

#[test]
fn windows_bind_frame_offsets_before_filters_and_decode_absolute_positions(
) -> Result<(), BuildError> {
    use FrameBound::*;
    let ranks = Window::new()
        .partition_by(Quote::retired()?)?
        .order_by(Quote::price()?, Order::Desc)?;
    let frame = Window::new().order_by(Quote::id()?, Order::Asc)?.frame(
        FrameMode::Rows,
        Preceding(3),
        Following(1),
    )?;
    let make = || {
        page().window(
            Quote::id()?,
            (ranks.rank(), frame.over(Quote::price()?.sum())),
        )
    };
    let mut r = reader(vec![vec![val("1"), val("17"), None]]);
    assert_eq!(
        r.all(make()?).unwrap(),
        [(Id::new(1).unwrap(), (17_u64, None::<i128>))]
    );
    assert_eq!(
        r.sql,
        concat!(
            r#"SELECT "id", RANK() OVER (PARTITION BY "retired_in" ORDER BY "price" DESC) AS "pack.window.2", "#,
            r#"SUM("price") OVER (ORDER BY "id" ASC ROWS BETWEEN $1 PRECEDING AND $2 FOLLOWING) AS "pack.window.3" "#,
            r#"FROM "public"."quotes" WHERE "sku" = $3 ORDER BY "id" DESC LIMIT $4"#
        )
    );
    assert_eq!(
        r.bindings,
        [
            b"3".to_vec(),
            b"1".to_vec(),
            b"x'$1".to_vec(),
            b"2".to_vec()
        ]
    );
    for (rank, sum, invalid) in [("0", "10", 1), ("1", "broken", 2)] {
        r.reply = Ok(vec![vec![val("1"), val(rank), val(sum)]]);
        assert!(
            matches!(r.all(make()?), Err(FetchError::Decode { row: 0, error: RowError::Invalid {column, ..} }) if column == invalid)
        );
    }
    Ok(())
}

#[test]
fn windows_validate_frame_scopes_and_share_the_filter_budget() -> Result<(), BuildError> {
    use FrameBound::*;
    let window = || Window::<Quote>::new();
    for (a, b) in [
        (Following(1), CurrentRow),
        (UnboundedFollowing, UnboundedFollowing),
        (UnboundedPreceding, UnboundedPreceding),
    ] {
        assert_eq!(
            window().frame(FrameMode::Rows, a, b).err(),
            Some(BuildError::WindowFrame)
        );
    }
    assert_eq!(
        window()
            .frame(FrameMode::Range, Preceding(2), CurrentRow)
            .err(),
        Some(BuildError::WindowFrame)
    );
    let groups = window().frame(FrameMode::Groups, Preceding(1), CurrentRow)?;
    assert_eq!(
        page().window(Quote::id()?, groups.over(count_rows())).err(),
        Some(BuildError::WindowFrame)
    );
    let hidden = window().partition_by(Column::<Quote, Id>::new("hidden")?)?;
    assert_eq!(
        page().window(Quote::id()?, hidden.rank()).err(),
        Some(BuildError::UnknownColumn)
    );
    assert_eq!(
        page()
            .window(Quote::id()?, window().over(Quote::id()?.count_distinct()))
            .err(),
        Some(BuildError::WindowDistinct)
    );
    let mut full = Quote::select(PageLimit::new(2).unwrap())?;
    full.where_in(&Quote::id()?, &[Id::new(1).unwrap(); 15])?;
    let bounded = window().frame(FrameMode::Rows, Preceding(1), CurrentRow)?;
    assert_eq!(
        full.window(Quote::id()?, bounded.over(count_rows())).err(),
        Some(BuildError::TooManyBindings)
    );
    Ok(())
}

#[test]
fn window_navigation_preserves_mapped_validation_and_parameter_order() -> Result<(), BuildError> {
    use FrameBound::*;
    let name = Quote::label()?;
    let fallback = Text::parse(b"'$2", 4).unwrap();
    let w = Window::new().order_by(Quote::id()?, Order::Asc)?;
    let near = Window::new()
        .range_by(Quote::price()?, Order::Desc, Preceding(25), CurrentRow)?
        .exclude(FrameExclusion::Ties);
    let report = || {
        page().window(
            Quote::id()?,
            (
                w.lag_by(name, 2, Some(&fallback))?,
                near.nth_value(name, 1)?,
            ),
        )
    };
    let mut r = reader(vec![vec![val("1"), val("'$2"), None]]);
    let rows = r.all(report()?).unwrap();
    assert_eq!(rows[0].1, (Some(fallback.clone()), None));
    assert!(r
        .sql
        .contains(r#"LAG("sku", $1, $2) OVER (ORDER BY "id" ASC)"#));
    assert!(r.sql.contains(r#"NTH_VALUE("sku", $3) OVER (ORDER BY "price" DESC RANGE BETWEEN $4 PRECEDING AND CURRENT ROW EXCLUDE TIES)"#));
    assert!(r
        .sql
        .ends_with(r#"WHERE "sku" = $5 ORDER BY "id" DESC LIMIT $6"#));
    assert_eq!(
        r.bindings,
        [b"2".as_slice(), b"'$2", b"1", b"25", b"x'$1", b"2"]
    );
    r.reply = Ok(vec![vec![val("1"), None, val("oversized")]]);
    assert!(matches!(
        r.all(report()?),
        Err(FetchError::Decode {
            row: 0,
            error: RowError::Invalid {
                column: 2,
                code: FieldCode::TooLong
            }
        })
    ));
    Ok(())
}

#[test]
fn window_distances_and_navigation_require_valid_arguments() -> Result<(), BuildError> {
    use FrameBound::*;
    let w = Window::new().order_by(Quote::id()?, Order::Asc)?;
    assert_eq!(
        w.nth_value(Quote::price()?, 0).err(),
        Some(BuildError::WindowFrame)
    );
    let long = Text::parse(b"longer", 8).unwrap();
    assert_eq!(
        w.lead_by(Quote::label()?, 1, Some(&long)).err(),
        Some(BuildError::InvalidValue {
            column: "sku",
            code: FieldCode::TooLong
        })
    );
    let hidden = Column::<Quote, Id>::new("missing")?;
    assert_eq!(
        page().window(Quote::id()?, w.first_value(hidden)).err(),
        Some(BuildError::UnknownColumn)
    );
    let range = |window: Window<Quote>, offset| {
        window.range_by(Quote::price()?, Order::Asc, Preceding(offset), CurrentRow)
    };
    assert_eq!(
        range(Window::new(), -1).err(),
        Some(BuildError::WindowFrame)
    );
    assert_eq!(range(w.clone(), 1).err(), Some(BuildError::WindowFrame));
    assert_eq!(
        range(Window::new(), 1)?
            .order_by(Quote::id()?, Order::Asc)
            .err(),
        Some(BuildError::WindowFrame)
    );
    let mut full = base(2);
    full.where_in(&Quote::id()?, &[Id::new(1).unwrap(); 14])?;
    assert_eq!(
        full.window(Quote::id()?, w.lead_by(Quote::price()?, 1, Some(&0))?)
            .err(),
        Some(BuildError::TooManyBindings)
    );
    Ok(())
}

#[test]
fn window_intervals_bind_the_unit_and_reject_calendar_offsets_on_clocks() -> Result<(), BuildError>
{
    use FrameBound::*;
    use RangeInterval::*;
    let daily =
        Window::new().range_by(Hours::day()?, Order::Asc, Preceding(Days(7)), CurrentRow)?;
    let clock =
        |offset| Window::new().range_by(Hours::opens()?, Order::Asc, CurrentRow, Following(offset));
    assert_eq!(clock(Months(1)).err(), Some(BuildError::WindowFrame));
    assert_eq!(
        clock(Microseconds(u64::MAX)).err(),
        Some(BuildError::WindowFrame)
    );
    let values = (
        daily.over(count_rows()),
        clock(Microseconds(25))?.first_value(Hours::cutoff()?),
    );
    let q = Hours::select(PageLimit::new(3).unwrap())?.window(Hours::day()?, values)?;
    let mut r = reader(vec![]);
    r.all(q).unwrap();
    assert_eq!(r.bindings, [b"7 days".as_slice(), b"25 microseconds", b"3"]);
    Ok(())
}

#[test]
fn mapped_nullable_fields_preserve_order_and_bindings() -> Result<(), BuildError> {
    let mut r = reader(vec![vec![val("nut"), None], vec![val("bolt"), val("3")]]);
    r.dialect = Dialect::Sqlite;
    let rows = r
        .pluck(page(), (Quote::label()?, Quote::retired()?.optional()))
        .unwrap();
    assert_eq!(
        r.sql,
        r#"SELECT "sku", "retired_in" FROM "public"."quotes" WHERE "sku" = ?1 ORDER BY "id" DESC LIMIT ?2"#
    );
    assert_eq!(r.bindings, [b"x'$1".to_vec(), b"2".to_vec()]);
    assert_eq!(r.cap, 2);
    assert_eq!(rows[0], (Text::parse(b"nut", 4).unwrap(), None));
    assert_eq!(rows[1].1, Id::new(3));
    assert!(r.pluck(page(), Quote::price()?).unwrap().is_empty());
    Ok(())
}

#[test]
fn invalid_projection_is_rejected_before_io() -> Result<(), BuildError> {
    let mut r = reader(vec![]);
    assert!(matches!(
        r.pluck(page(), Quote::retired()?),
        Err(FetchError::Build(BuildError::ProjectionNullability {
            column: "retired_in"
        }))
    ));
    assert!(matches!(
        r.pluck(page(), Quote::id()?.optional()),
        Err(FetchError::Build(_))
    ));
    assert_eq!(
        r.pluck(page(), Column::<Quote, Id>::new("other")?),
        Err(FetchError::Build(BuildError::UnknownColumn))
    );
    assert!(r.sql.is_empty());
    Ok(())
}

#[test]
fn projected_rows_validate_width_domain_and_cardinality() -> Result<(), BuildError> {
    let mut r = reader(vec![
        vec![val("1"), val("nut")],
        vec![val("2"), val("toolong")],
    ]);
    assert!(matches!(
        r.pluck(page(), (Quote::id()?, Quote::label()?)),
        Err(FetchError::Decode {
            row: 1,
            error: RowError::Invalid { column: 1, .. }
        })
    ));
    assert!(matches!(
        reader(vec![vec![]]).pluck(page(), Quote::id()?),
        Err(FetchError::Decode {
            error: RowError::FieldCount { .. },
            ..
        })
    ));
    assert!(matches!(
        reader(vec![vec![None]]).pluck(page(), Quote::price()?),
        Err(FetchError::Decode {
            error: RowError::Null { column: 0 },
            ..
        })
    ));
    assert!(matches!(
        reader(vec![vec![]; 3]).pluck(page(), Quote::price()?),
        Err(FetchError::TooManyRows {
            limit: 2,
            actual: 3
        })
    ));
    let mut q = page();
    q.with_limit(PageLimit::new(1).unwrap());
    let mut r = reader(vec![vec![val("1")], vec![val("2")]]);
    assert_eq!(
        r.pluck_one(q, Quote::id()?),
        Err(FetchError::TooManyRows {
            limit: 1,
            actual: 2
        })
    );
    assert_eq!(r.cap, 2);
    assert_eq!(
        r.pluck_one(page(), Quote::retired()?.optional()).unwrap(),
        None
    );
    assert_eq!(
        reader(vec![vec![None]])
            .pluck_one(page(), Quote::retired()?.optional())
            .unwrap(),
        Some(None)
    );
    Ok(())
}

#[test]
fn page_aggregates_deduplicate_inputs_and_preserve_wide_results() -> Result<(), BuildError> {
    let mut r = reader(vec![vec![
        val("18446744073709551614"),
        val("9223372036854775807.0000"),
        val("1"),
    ]]);
    let (sum, avg, count) = r
        .aggregate(
            page(),
            (
                Quote::price()?.sum(),
                Quote::price()?.avg(),
                Quote::retired()?.count_distinct(),
            ),
        )
        .unwrap();
    assert_eq!(
        r.sql,
        r#"SELECT SUM("price"), AVG("price"), COUNT(DISTINCT "retired_in") FROM (SELECT "price", "retired_in" FROM "public"."quotes" WHERE "sku" = $1 ORDER BY "id" DESC LIMIT $2) AS page"#
    );
    assert_eq!(r.bindings, [b"x'$1".to_vec(), b"2".to_vec()]);
    assert_eq!(r.cap, 1);
    assert_eq!(sum, Some(2 * i128::from(i64::MAX)));
    assert_eq!(avg.unwrap().as_str(), "9223372036854775807.0000");
    assert_eq!(count, 1);
    Ok(())
}

#[test]
fn full_scope_keeps_filters_and_empty_input_semantics() -> Result<(), BuildError> {
    let mut r = reader(vec![vec![val("0"), None, None, None, None]]);
    let results = r
        .aggregate_all(
            page(),
            (
                Quote::retired()?.count(),
                Quote::id()?.min(),
                Quote::label()?.max(),
                Quote::price()?.sum(),
                Quote::price()?.avg(),
            ),
        )
        .unwrap();
    assert_eq!(results, (0, None, None, None, None));
    assert_eq!(
        r.sql,
        r#"SELECT COUNT("retired_in"), MIN("id"), MAX("sku"), SUM("price"), AVG("price") FROM "public"."quotes" WHERE "sku" = $1"#
    );
    assert_eq!(r.bindings, [b"x'$1".to_vec()]);
    assert_eq!(r.cap, 1);
    Ok(())
}

#[test]
fn aggregate_replies_reject_bad_scalars_and_missing_rows() -> Result<(), BuildError> {
    assert_eq!(
        reader(vec![]).aggregate(page(), Quote::price()?.sum()),
        Err(FetchError::MissingScalar)
    );
    assert_eq!(
        reader(vec![vec![]; 2]).aggregate(page(), Quote::id()?.count()),
        Err(FetchError::TooManyRows {
            limit: 1,
            actual: 2
        })
    );
    for bad in ["-1", "3"] {
        assert!(matches!(
            reader(vec![vec![val(bad)]]).aggregate(page(), Quote::id()?.count()),
            Err(FetchError::Decode { .. })
        ));
    }
    for bad in ["1e2", "", "1.", ".1", "-", "NaN", "1.0.0", "1 2"] {
        assert!(matches!(
            reader(vec![vec![val(bad)]]).aggregate(page(), Quote::price()?.avg()),
            Err(FetchError::Decode { .. })
        ));
    }
    for bad in ["+1", "-0", "01", "170141183460469231731687303715884105728"] {
        assert!(matches!(
            reader(vec![vec![val(bad)]]).aggregate(page(), Quote::price()?.sum()),
            Err(FetchError::Decode { .. })
        ));
    }
    assert!(matches!(
        reader(vec![vec![val("toolong")]]).aggregate(page(), Quote::label()?.min()),
        Err(FetchError::Decode { .. })
    ));
    Ok(())
}

#[test]
fn pick_requires_order_and_limits_the_read_to_one() -> Result<(), BuildError> {
    let mut r = reader(vec![vec![val("11")]]);
    let unordered = Quote::select(PageLimit::new(3).unwrap())?;
    assert_eq!(
        r.pick(unordered, Quote::id()?),
        Err(FetchError::MissingOrder)
    );
    assert!(r.sql.is_empty());
    assert_eq!(r.pick(page(), Quote::id()?).unwrap(), Id::new(11));
    assert_eq!(r.cap, 1);
    assert_eq!(r.bindings, [b"x'$1".to_vec(), b"1".to_vec()]);
    Ok(())
}

#[test]
fn aggregate_all_keeps_cursor_and_decodes_signed_numeric_values() -> Result<(), BuildError> {
    let mut r = reader(vec![vec![val("-3"), val("-1.500"), val("20")]]);
    let query = Quote::select(PageLimit::new(2).unwrap())?.page_by(
        Quote::id()?,
        Order::Desc,
        Id::new(12),
    )?;
    let (sum, avg, count) = r
        .aggregate_all(
            query,
            (
                Quote::price()?.sum(),
                Quote::price()?.avg(),
                Quote::id()?.count(),
            ),
        )
        .unwrap();
    assert_eq!(sum, Some(-3));
    assert_eq!(avg.unwrap().to_string(), "-1.500");
    assert_eq!(count, 20);
    assert!(r.sql.ends_with(r#"WHERE "id" < $1"#));
    assert_eq!(r.bindings, [b"12".to_vec()]);
    Ok(())
}

#[test]
fn nested_tuples_share_one_projection_width_budget() -> Result<(), BuildError> {
    let four = || {
        (
            Quote::price().unwrap(),
            Quote::price().unwrap(),
            Quote::price().unwrap(),
            Quote::price().unwrap(),
        )
    };
    let sixteen = || (four(), four(), four(), four());
    let full = || (sixteen(), sixteen(), sixteen(), sixteen());
    let mut r = reader(vec![vec![val("5"); 64]]);
    assert!(matches!(
        r.pluck(page(), (full(), Quote::id()?)),
        Err(FetchError::Build(BuildError::ColumnCount))
    ));
    assert!(r.sql.is_empty());
    let rows = r.pluck(page(), full()).unwrap();
    assert_eq!(rows[0].3 .3 .3, 5);
    Ok(())
}

#[test]
fn projection_errors_keep_the_adapter_and_domain_distinct() -> Result<(), BuildError> {
    let mut r = reader(vec![]);
    r.reply = Err(());
    assert_eq!(
        r.pluck(page(), Quote::price()?),
        Err(FetchError::Adapter(()))
    );
    r.reply = Err(());
    assert_eq!(
        r.aggregate_all(page(), Quote::price()?.avg()),
        Err(FetchError::Adapter(()))
    );

    let price = Quote::price()?.validate_with(|n| {
        if *n > 0 {
            Ok(())
        } else {
            Err(FieldCode::OutOfRange {
                min: 1,
                max: i64::MAX,
            })
        }
    });
    r.reply = Ok(vec![vec![val("1"), val("-1")]]);
    assert_eq!(
        r.aggregate(page(), (Quote::id()?.count(), price.min())),
        Err(FetchError::Decode {
            row: 0,
            error: RowError::Invalid {
                column: 1,
                code: FieldCode::OutOfRange {
                    min: 1,
                    max: i64::MAX
                }
            }
        })
    );
    Ok(())
}

fn base(limit: u16) -> Select<Quote> {
    Quote::select(PageLimit::new(limit).unwrap()).unwrap()
}

#[test]
fn group_after_filter_before_limit_with_nullable_key_and_bound_having() -> Result<(), BuildError> {
    let mut scope = base(1);
    scope.eq(&Quote::label()?, &Text::parse(b"x'$1", 4).unwrap())?;
    let mut report = scope.group_by(Quote::retired()?.optional())?;
    report
        .having(count_rows().gte(&2))?
        .having(Quote::price()?.sum().gt(&-30))?
        .order_by(Quote::price()?.sum(), Order::Desc)?;
    let mut r = reader(vec![vec![None, val("3"), val("0"), val("-20")]]);
    let rows = r
        .grouped(
            report,
            (
                count_rows(),
                Quote::retired()?.count(),
                Quote::price()?.sum(),
            ),
        )
        .unwrap();
    assert_eq!(rows, vec![(None, (3, 0, Some(-20)))]);
    assert_eq!(
        r.sql,
        r#"SELECT "retired_in", COUNT(*), COUNT("retired_in"), SUM("price") FROM "public"."quotes" WHERE "sku" = $1 GROUP BY "retired_in" HAVING COUNT(*) >= $2 AND SUM("price") > $3 ORDER BY SUM("price") DESC, "retired_in" ASC LIMIT $4"#
    );
    assert_eq!(
        r.bindings,
        [
            b"x'$1".to_vec(),
            b"2".to_vec(),
            b"-30".to_vec(),
            b"1".to_vec()
        ]
    );
    assert_eq!(r.cap, 1);
    Ok(())
}

#[test]
fn compound_groups_keep_explicit_key_order_and_typed_thresholds() -> Result<(), BuildError> {
    let mut scope = base(3);
    scope.order_by(&Quote::price()?, Order::Desc)?;
    let mut report = scope.group_by((Quote::label()?, Quote::price()?))?;
    report.having(Quote::label()?.max().eq(&Text::parse(b"x'$1", 4).unwrap()))?;
    let mut r = reader(vec![vec![val("nut"), val("-5"), val("2")]]);
    r.dialect = Dialect::Sqlite;
    let rows = r.grouped(report, Quote::id()?.count_distinct()).unwrap();
    assert_eq!(rows, vec![((Text::parse(b"nut", 4).unwrap(), -5), 2)]);
    assert_eq!(
        r.sql,
        r#"SELECT "sku", "price", COUNT(DISTINCT "id") FROM "public"."quotes" GROUP BY "sku", "price" HAVING MAX("sku") = ?1 ORDER BY "price" DESC, "sku" ASC LIMIT ?2"#
    );
    assert_eq!(r.bindings, [b"x'$1".to_vec(), b"3".to_vec()]);
    Ok(())
}

#[test]
fn group_validation_checks_all_references_before_io() -> Result<(), BuildError> {
    assert!(matches!(
        page().group_by(Quote::price()?),
        Err(BuildError::UngroupedOrder)
    ));
    assert!(matches!(
        base(1).group_by(Quote::retired()?),
        Err(BuildError::ProjectionNullability { .. })
    ));
    assert!(matches!(
        base(1).group_by((Quote::id()?, Quote::id()?)),
        Err(BuildError::DuplicateColumn)
    ));
    let mut q = base(1).group_by(Quote::id()?)?;
    let foreign = || Column::<Quote, i64>::new("absent").unwrap();
    assert!(matches!(
        q.having(foreign().sum().gt(&0)),
        Err(BuildError::UnknownColumn)
    ));
    assert!(matches!(
        q.order_by(foreign().min(), Order::Asc),
        Err(BuildError::UnknownColumn)
    ));
    assert!(matches!(
        q.having(count_rows().lt(&u64::MAX)),
        Err(BuildError::InvalidBinding)
    ));
    let mut r = reader(vec![]);
    assert_eq!(
        r.grouped(q, foreign().sum()),
        Err(FetchError::Build(BuildError::UnknownColumn))
    );
    assert!(r.sql.is_empty());
    Ok(())
}

#[test]
fn rejected_having_preserves_the_last_slot_for_limit() -> Result<(), BuildError> {
    let mut q = base(4);
    q.where_in(&Quote::price()?, &[10; 14])?;
    let mut report = q.group_by(Quote::label()?)?;
    report.having(count_rows().gt(&1))?;
    assert!(matches!(
        report.having(count_rows().lt(&2)),
        Err(BuildError::TooManyBindings)
    ));
    let mut r = reader(vec![]);
    assert!(r.grouped(report, count_rows()).unwrap().is_empty());
    assert_eq!(r.bindings.len(), 16);
    assert!(r
        .sql
        .ends_with(r#"HAVING COUNT(*) > $15 ORDER BY "sku" ASC LIMIT $16"#));
    Ok(())
}

#[test]
fn grouped_rows_enforce_shape_and_limit() -> Result<(), BuildError> {
    let group = || base(1).group_by(Quote::label().unwrap()).unwrap();
    assert_eq!(
        reader(vec![vec![]; 2]).grouped(group(), count_rows()),
        Err(FetchError::TooManyRows {
            limit: 1,
            actual: 2
        })
    );
    for raw in [
        vec![None, val("1")],
        vec![val("large"), val("1")],
        vec![val("nut")],
        vec![val("nut"), val("-1")],
    ] {
        assert!(matches!(
            reader(vec![raw]).grouped(group(), count_rows()),
            Err(FetchError::Decode { .. })
        ));
    }
    let mut r = reader(vec![vec![val("1")]]);
    assert_eq!(r.aggregate(page(), count_rows()).unwrap(), 1);
    assert!(r.sql.starts_with("SELECT COUNT(*) FROM (SELECT 1 FROM "));
    Ok(())
}

#[test]
fn distinct_keeps_filters_and_completes_order_from_selected_keys() -> Result<(), BuildError> {
    let mut scope = base(3);
    scope
        .gt(&Quote::price()?, &10)?
        .order_by(&Quote::retired()?, Order::Desc)?;
    let mut r = reader(vec![vec![val("nut"), None]]);
    let rows = r
        .pluck(
            scope.distinct(),
            (Quote::label()?, Quote::retired()?.optional()),
        )
        .unwrap();
    assert_eq!(rows, vec![(Text::parse(b"nut", 4).unwrap(), None)]);
    assert_eq!(
        r.sql,
        r#"SELECT DISTINCT "sku", "retired_in" FROM "public"."quotes" WHERE "price" > $1 ORDER BY "retired_in" DESC, "sku" ASC LIMIT $2"#
    );
    assert_eq!(r.bindings, [b"10".to_vec(), b"3".to_vec()]);
    assert_eq!(r.cap, 3);
    Ok(())
}

#[test]
fn distinct_on_requires_key_prefix_and_explicit_precedence() -> Result<(), BuildError> {
    let mut r = reader(vec![]);
    let mut key_only = base(3);
    key_only
        .order_by(&Quote::label()?, Order::Asc)?
        .order_by(&Quote::label()?, Order::Desc)?;
    for scope in [base(2), key_only, page()] {
        assert!(matches!(
            scope.distinct_on(Quote::label()?),
            Err(BuildError::DistinctOrder)
        ));
    }
    assert_eq!(
        r.pluck(page().distinct(), Quote::label()?),
        Err(FetchError::Build(BuildError::DistinctOrder))
    );
    assert_eq!(
        r.pluck(base(1).distinct(), (Quote::id()?, Quote::id()?)),
        Err(FetchError::Build(BuildError::DuplicateColumn))
    );
    r.dialect = Dialect::Sqlite;
    let mut valid = base(1);
    valid
        .order_by(&Quote::label()?, Order::Asc)?
        .order_by(&Quote::id()?, Order::Asc)?;
    assert_eq!(
        r.pluck(valid.distinct_on(Quote::label()?)?, Quote::id()?),
        Err(FetchError::Build(BuildError::UnsupportedDialect))
    );
    assert!(r.sql.is_empty());
    Ok(())
}

#[test]
fn distinct_on_can_select_different_fields_and_orders_before_limit() -> Result<(), BuildError> {
    let mut scope = base(2);
    scope
        .is_not_null(&Quote::retired()?)?
        .order_by(&Quote::label()?, Order::Asc)?
        .order_by(&Quote::retired()?, Order::Asc)?
        .order_by(&Quote::price()?, Order::Desc)?
        .order_by(&Quote::id()?, Order::Asc)?;
    let mut r = reader(vec![vec![val("10")]]);
    let ids = r
        .pluck(
            scope.distinct_on((Quote::label()?, Quote::retired()?.optional()))?,
            Quote::id()?,
        )
        .unwrap();
    assert_eq!(ids, vec![Id::new(10).unwrap()]);
    assert_eq!(
        r.sql,
        r#"SELECT DISTINCT ON ("sku", "retired_in") "id" FROM "public"."quotes" WHERE "retired_in" IS NOT NULL ORDER BY "sku" ASC, "retired_in" ASC, "price" DESC, "id" ASC LIMIT $1"#
    );
    assert_eq!(r.bindings, [b"2".to_vec()]);
    Ok(())
}

#[test]
fn grouping_keys_and_measures_share_the_wire_width_budget() -> Result<(), BuildError> {
    let four = || {
        (
            count_rows::<Quote>(),
            count_rows::<Quote>(),
            count_rows::<Quote>(),
            count_rows::<Quote>(),
        )
    };
    let sixteen = || (four(), four(), four(), four());
    let mut r = reader(vec![]);
    let report = base(1).group_by(Quote::label()?)?;
    let result = r.grouped(report, (sixteen(), sixteen(), sixteen(), sixteen()));
    assert!(matches!(
        result,
        Err(FetchError::Build(BuildError::ColumnCount))
    ));
    assert!(r.sql.is_empty());
    Ok(())
}

#[test]
fn grouping_compares_exact_thresholds_and_rejects_invalid_values() -> Result<(), BuildError> {
    let mut report = base(1).group_by(Quote::label()?)?;
    let threshold = Decimal::parse(b"-1.2500").unwrap();
    report
        .having(Quote::price()?.avg().lte(&threshold))?
        .having(Quote::price()?.sum().gte(&i128::MIN))?
        .having(Quote::retired()?.max().lt(&Id::new(42).unwrap()))?;
    let mut r = reader(vec![]);
    assert!(r.grouped(report, count_rows()).unwrap().is_empty());
    assert_eq!(
        r.bindings,
        [
            b"-1.2500".to_vec(),
            i128::MIN.to_string().into_bytes(),
            b"42".to_vec(),
            b"1".to_vec()
        ]
    );
    for input in ["", "1;", "1e1", "NULL", "3 OR 1=1"] {
        assert!(Decimal::parse(input.as_bytes()).is_none());
    }
    assert!(Decimal::parse(&[b'1'; 8193]).is_none());
    Ok(())
}

#[test]
fn distinct_decoding_propagates_errors_and_respects_page_bound() -> Result<(), BuildError> {
    let mut r = reader(vec![vec![]; 2]);
    assert_eq!(
        r.pluck(base(1).distinct(), Quote::price()?),
        Err(FetchError::TooManyRows {
            limit: 1,
            actual: 2
        })
    );
    r.reply = Ok(vec![vec![val("longer")]]);
    assert!(matches!(
        r.pluck(base(1).distinct(), Quote::label()?),
        Err(FetchError::Decode { row: 0, .. })
    ));
    r.reply = Err(());
    assert_eq!(
        r.pluck(base(1).distinct(), Quote::label()?),
        Err(FetchError::Adapter(()))
    );
    r.reply = Err(());
    assert_eq!(
        r.grouped(base(1).group_by(Quote::label()?)?, count_rows()),
        Err(FetchError::Adapter(()))
    );
    Ok(())
}

#[test]
fn distinct_on_checks_the_whole_composite_key_before_the_winner() -> Result<(), BuildError> {
    let keys = || {
        (
            Quote::label().unwrap(),
            Quote::retired().unwrap().optional(),
        )
    };
    let mut incomplete = base(1);
    incomplete.order_by(&Quote::label()?, Order::Asc)?;
    let mut interleaved = base(1);
    interleaved
        .order_by(&Quote::label()?, Order::Asc)?
        .order_by(&Quote::id()?, Order::Asc)?
        .order_by(&Quote::retired()?, Order::Asc)?;
    let mut repeated = base(1);
    repeated
        .order_by(&Quote::label()?, Order::Asc)?
        .order_by(&Quote::retired()?, Order::Asc)?
        .order_by(&Quote::label()?, Order::Asc)?;
    for query in [incomplete, interleaved, repeated] {
        assert!(matches!(
            query.distinct_on(keys()),
            Err(BuildError::DistinctOrder)
        ));
    }

    Ok(())
}

#[test]
fn optional_cursor_keeps_null_ties_and_owns_text_checkpoints() -> Result<(), BuildError> {
    let keys = (Quote::retired()?.optional(), Quote::label()?, Quote::id()?);
    let order = (Order::DescNullsFirst, Order::Asc, Order::Desc);
    let label = Text::parse(b"A'$1", 4).unwrap();
    let after = (None, label.clone(), Id::new(9).unwrap());
    let mut scan = base(2).batches(keys, order, Some(after.clone()))?;
    let mut r = reader(vec![
        vec![val("8"), val("A'$1"), val("10"), None],
        vec![val("6"), val("z"), val("10"), val("5")],
    ]);
    assert_eq!(r.next_batch(&mut scan).unwrap().unwrap().len(), 2);
    assert!(r.sql.contains(r#""retired_in" IS NOT NULL OR ("retired_in" IS NULL AND ("sku" COLLATE "C" > $1 OR ("sku" COLLATE "C" = $2 AND "id" < $3)))"#));
    assert!(r.sql.ends_with(
        r#"ORDER BY "retired_in" DESC NULLS FIRST, "sku" COLLATE "C" ASC, "id" DESC LIMIT $4"#
    ));
    assert_eq!(r.bindings, [label.as_bytes(), label.as_bytes(), b"9", b"2"]);
    let checkpoint = scan.last_seen();
    assert_eq!(
        checkpoint,
        Some((
            Id::new(5),
            Text::parse(b"z", 4).unwrap(),
            Id::new(6).unwrap()
        ))
    );
    // The second row jumps back into the exhausted NULL group.
    r.reply = Ok(vec![
        vec![val("1"), val("B"), val("1"), val("4")],
        vec![val("7"), val("Z"), val("1"), None],
    ]);
    assert_eq!(
        r.next_batch(&mut scan).err(),
        Some(FetchError::InvalidCursor { row: 1 })
    );
    assert_eq!(scan.last_seen(), checkpoint);
    assert_eq!(r.bindings.len(), 6);
    let page = base(2).page_by(keys, order, Some(after))?;
    r.reply = Ok(vec![]);
    assert!(r.last(page).unwrap().is_none());
    assert!(r.sql.ends_with(
        r#"ORDER BY "retired_in" ASC NULLS LAST, "sku" COLLATE "C" DESC, "id" ASC LIMIT $4"#
    ));
    Ok(())
}

#[test]
fn optional_cursor_inclusive_bounds_negate_only_two_valued_comparisons() -> Result<(), BuildError> {
    // IDs are unique, so a nullable final field is safe. Starting at NULL
    // with NULLS FIRST leaves no earlier value within the same ID.
    let first = Id::new(1).unwrap();
    let last = Id::new(3).unwrap();
    let mut scan = base(2).batches_in(
        (Quote::id()?, Quote::retired()?.optional()),
        (Order::Asc, Order::AscNullsFirst),
        (first, None)..=(last, Some(first)),
        None,
    )?;
    let mut r = reader(vec![vec![val("3"), val("abc"), val("2"), None]]);
    assert_eq!(r.next_batch(&mut scan).unwrap().unwrap().len(), 1);
    assert!(r
        .sql
        .contains(r#"NOT (("id" < $1 OR ("id" = $2 AND FALSE)))"#));
    assert!(r
        .sql
        .contains(r#"NOT (("id" > $3 OR ("id" = $4 AND ("retired_in" > $5) IS TRUE)))"#));
    assert_eq!(scan.last_seen(), Some((last, None)));
    Ok(())
}

#[test]
fn optional_cursor_requires_null_order_and_reserves_the_largest_seek() -> Result<(), BuildError> {
    let id = Quote::id()?;
    let keys = (Quote::retired()?.optional(), id);
    let order = (Order::AscNullsLast, Order::Asc);
    assert_eq!(
        base(2).page_by(keys, (Order::Asc, Order::Asc), None).err(),
        Some(BuildError::MissingNullOrder)
    );
    assert_eq!(
        base(2)
            .page_by((Quote::price()?.optional(), id), order, None)
            .err(),
        Some(BuildError::NotNullable)
    );
    let mut full = base(2);
    full.where_in(&id, &[Id::new(1).unwrap(); 13])?;
    assert_eq!(
        full.batches(keys, order, Some((None, Id::new(2).unwrap())))
            .err(),
        Some(BuildError::TooManyBindings)
    );
    Ok(())
}

#[test]
fn session_advances_heterogeneous_keys_at_signed_extremes() -> Result<(), BuildError> {
    model! {
        struct Entry("entries") {
            live: bool,
            price: i64 => "cents",
            id: Id,
        }
    }

    let mut cursor = Entry::select(PageLimit::new(3).unwrap())?.batches(
        (Entry::live()?, Entry::price()?, Entry::id()?),
        (Order::Desc, Order::Asc, Order::Desc),
        Some((true, i64::MAX, Id::new(3).unwrap())),
    )?;
    let max = val("9223372036854775807");
    let min = val("-9223372036854775808");
    let mut session = reader(vec![
        vec![val("t"), max.clone(), val("2")],
        vec![val("f"), min.clone(), val("9")],
        vec![val("f"), min, val("1")],
    ]);
    let rows = session.next_batch(&mut cursor).unwrap().unwrap();
    let condition = concat!(
        r#"WHERE ("live" < $1 OR ("live" = $2 AND ("cents" > $3 OR "#,
        r#"("cents" = $4 AND "id" < $5)))) ORDER BY "live" DESC, "cents" ASC, "id" DESC LIMIT $6"#,
    );
    assert!(session.sql.ends_with(condition));
    assert_eq!(
        &session.bindings[2..4],
        &[max.clone().unwrap(), max.unwrap()]
    );
    assert_eq!(rows.len(), 3);
    assert_eq!(
        cursor.last_seen(),
        Some((false, i64::MIN, Id::new(1).unwrap()))
    );
    assert!(session.next_batch(&mut cursor).unwrap().is_none());
    Ok(())
}

#[test]
fn widest_cursor_uses_all_filter_bindings() -> Result<(), BuildError> {
    model! {
        struct Entry("entries") {
            a: i64, b: i64, c: i64, d: i64, e: i64, f: i64, g: i64, h: i64,
        }
    }
    use Order::Asc;
    let keys = (
        Entry::a()?,
        Entry::b()?,
        Entry::c()?,
        Entry::d()?,
        Entry::e()?,
        Entry::f()?,
        Entry::g()?,
        Entry::h()?,
    );
    let mut scan = Entry::select(PageLimit::new(1).unwrap())?.batches(
        keys,
        (Asc, Asc, Asc, Asc, Asc, Asc, Asc, Asc),
        Some((1, 2, 3, 4, 5, 6, 7, 8)),
    )?;
    let mut session = reader(vec![]);
    assert!(session.next_batch(&mut scan).unwrap().is_none());
    assert!(session.sql.ends_with("LIMIT $16"));
    let values: Vec<_> = [1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 1]
        .iter()
        .map(|n| n.to_string().into_bytes())
        .collect();
    assert_eq!(session.bindings, values);
    Ok(())
}

model! {
    #[derive(Debug, PartialEq, Eq)]
    struct Event("events") {
        at: Timestamp => "occurred_at",
        expires: Option<Timestamp>,
    }
}

#[test]
fn timestamp_decodes_casts_and_binds_the_same_instant() -> Result<(), BuildError> {
    let at = Timestamp::parse(b"2024-02-29T23:59:59.123456Z").unwrap();
    let record = Event::from_row(&[val("2024-03-01 05:44:59.123456+05:45"), None]).unwrap();
    assert_eq!(record, Event { at, expires: None });
    assert_eq!(Event::at()?.cast(b"2024-02-29 16:59:59.123456-07"), Ok(at));
    let change = Event::insert()?
        .set(Event::at()?, &at)?
        .set_null(Event::expires()?)?
        .statement()?;
    assert_eq!(
        change.bindings(),
        &[val("2024-02-29T23:59:59.123456Z"), None]
    );
    assert_eq!(Param::Timestamp(at).to_bytes(), at.to_string().into_bytes());
    let rows = vec![vec![val("2024-02-29 23:59:59.123456+00"), None]];
    let mut tx = reader(rows);
    let page = Event::select(PageLimit::new(1).unwrap())?;
    assert_eq!(
        tx.pluck(page, (Event::at()?, Event::expires()?.optional()))
            .unwrap(),
        [(at, None)]
    );
    assert_eq!(
        Event::from_row(&[val("2024-02-29 23:59:59"), None]),
        Err(RowError::Invalid {
            column: 0,
            code: FieldCode::InvalidValue
        })
    );
    Ok(())
}

#[test]
fn timestamp_extrema_support_bound_group_filters() -> Result<(), BuildError> {
    let at = Timestamp::from_unix_micros(-1).unwrap();
    let mut report = Event::select(PageLimit::new(2).unwrap())?.group_by(Event::at()?)?;
    report.having(Event::expires()?.max().gt(&at))?;
    let mut tx = reader(vec![vec![
        val("1969-12-31 15:59:59.999999-08"),
        val("1970-01-01 00:00:00+00"),
    ]]);
    let rows = tx.grouped(report, Event::expires()?.min()).unwrap();
    assert_eq!(rows, [(at, Timestamp::from_unix_micros(0))]);
    assert_eq!(tx.bindings, [at.to_bind_bytes(), b"2".to_vec()]);
    Ok(())
}

#[test]
fn timestamp_edits_and_cursors_compare_instants_with_an_id_tiebreaker() -> Result<(), BuildError> {
    model! {
        struct Log("logs") {
            id: Id,
            at: Timestamp,
        }
    }
    let start = Timestamp::from_unix_micros(-1).unwrap();
    let first = Log::from_row(&[val("2"), val("1970-01-01 05:29:59.999999+05:30")]).unwrap();
    let unchanged = first.edit(Log::id()?)?.set(Log::at()?, &start)?;
    assert!(unchanged.into_update().is_none());
    let mut scan = Log::select(PageLimit::new(2).unwrap())?.batches(
        (Log::at()?, Log::id()?),
        (Order::Asc, Order::Asc),
        Some((start, first.id)),
    )?;
    let mut tx = reader(vec![
        vec![val("3"), val("1969-12-31 15:59:59.999999-08")],
        vec![val("1"), val("1970-01-01 00:00:00+00")],
    ]);
    let rows = tx.next_batch(&mut scan).unwrap().unwrap();
    assert_eq!(rows[0].at, start);
    assert_eq!(rows[1].at.unix_micros(), 0);
    assert_eq!(scan.last_seen(), Some((rows[1].at, rows[1].id)));
    assert_eq!(tx.bindings[0], start.to_bind_bytes());
    Ok(())
}

#[test]
fn timestamp_normalizes_offsets_and_negative_epoch_fractions() {
    for (raw, expected) in [
        (
            "1969-12-31 23:59:59.999999+00",
            "1969-12-31T23:59:59.999999Z",
        ),
        ("2000-03-01T00:00:00.1+01:30", "2000-02-29T22:30:00.100000Z"),
        (
            "1900-03-01 00:00:00+00:00:01",
            "1900-02-28T23:59:59.000000Z",
        ),
        ("1999-12-31 23:30:00-01", "2000-01-01T00:30:00.000000Z"),
        ("0001-01-01T00:00:00Z", "0001-01-01T00:00:00.000000Z"),
        ("9999-12-31T23:59:59.999999Z", "9999-12-31T23:59:59.999999Z"),
    ] {
        let at = Timestamp::parse(raw.as_bytes()).unwrap();
        assert_eq!(at.to_string(), expected);
        assert_eq!(Timestamp::from_unix_micros(at.unix_micros()), Some(at));
        assert_eq!(Timestamp::parse(expected.as_bytes()), Some(at));
    }
    assert_eq!(
        Timestamp::from_unix_micros(-1).unwrap().to_string(),
        "1969-12-31T23:59:59.999999Z"
    );
    assert_eq!(
        Timestamp::parse(b"1970-01-01T00:00:00Z")
            .unwrap()
            .unix_micros(),
        0
    );
    assert!(Timestamp::from_unix_micros(i64::MIN).is_none());
    assert!(Timestamp::from_unix_micros(i64::MAX).is_none());
}

#[test]
fn timestamp_rejects_lossy_or_ambiguous_inputs() {
    for bad in [
        "",
        "infinity",
        "0000-01-01T00:00:00Z",
        "1900-02-29T00:00:00Z",
        "2024-04-31T00:00:00Z",
        "2024-00-01T00:00:00Z",
        "2024-01-00T00:00:00Z",
        "0001-01-01T00:00:00+01",
        "9999-12-31T23:00:00-01",
        "2000-01-01T24:00:00Z",
        "2000-01-01T23:59:60Z",
        "2000-01-01T00:00:00",
        "2000-01-01T00:00:00.1234567Z",
        "2000-01-01T00:00:00.Z",
        "2000-01-01T00:00:00Zx",
        "2000-01-01T00:00:00+16",
        "2000-01-01T00:00:00+02:60",
        "2000-01-01T00:00:00-01:00:60",
        "2000-01-01T00:00:00+0a",
    ] {
        assert_eq!(Timestamp::parse(bad.as_bytes()), None, "{bad}");
    }
}

model! {
    #[derive(Debug, PartialEq, Eq)]
    struct Rate("rates") {
        id: Id,
        #[validate(validate::decimal(5, 2))]
        amount: Decimal,
        rebate: Option<Decimal>,
    }
}

#[test]
fn decimal_fields_preserve_scale_and_compare_by_value() -> Result<(), BuildError> {
    let rate = Rate::from_row(&[val("1"), val("1.00"), None]).unwrap();
    let same = Rate::amount()?.cast(b"0001.0").unwrap();
    assert_eq!(same, rate.amount);
    assert_eq!(rate.amount.as_str(), "1.00");
    assert_eq!(Param::Decimal(&same).to_bytes(), b"0001.0");
    let no_op = rate.edit(Rate::id()?)?.set(Rate::amount()?, &same)?;
    assert!(no_op.into_update().is_none());
    let amount = Decimal::parse(b"-999.9900").unwrap();
    let write = Rate::insert()?
        .set(Rate::amount()?, &amount)?
        .set_null(Rate::rebate()?)?
        .statement()?;
    assert_eq!(write.bindings(), &[val("-999.9900"), None]);
    assert_eq!(Decimal::parse(b"-000.000"), Decimal::parse(b"0"));
    assert_ne!(Decimal::parse(b"-1"), Decimal::parse(b"1"));
    assert_ne!(Decimal::parse(b"0.01"), Decimal::parse(b"0.1"));
    assert_ne!(
        Decimal::parse(b"0.0000000000000000001"),
        Decimal::parse(b"0")
    );
    assert_eq!(
        Decimal::parse(b"9007199254740993.000"),
        Decimal::parse(b"9007199254740993")
    );
    assert_ne!(
        Decimal::parse(b"9007199254740993"),
        Decimal::parse(b"9007199254740992")
    );
    Ok(())
}

#[test]
fn decimal_limits_reject_rounding_overflow_and_nonfinite_values() -> Result<(), BuildError> {
    for bad in [
        "NaN",
        "Infinity",
        "-Infinity",
        "0.",
        ".1",
        "0.0.1",
        " 1",
        "1e2",
        "1.001",
        "-1000.00",
    ] {
        assert!(Rate::amount()?.cast(bad.as_bytes()).is_err(), "{bad}");
        assert!(matches!(
            Rate::from_row(&[val("1"), val(bad), None]),
            Err(RowError::Invalid { column: 1, .. })
        ));
    }
    let cent = Decimal::parse(b"0.01000").unwrap();
    assert!(validate::decimal(2, 2)(&cent).is_ok());
    assert!(validate::decimal(2, 3)(&cent).is_err());
    assert!(validate::decimal(0, 0)(&cent).is_err());
    assert!(validate::decimal(2, 0)(&cent).is_err());
    let extra = Decimal::parse(b"1.001").unwrap();
    assert!(Rate::insert()?.set(Rate::amount()?, &extra).is_err());
    assert!(Rate::from_row(&[val("1"), val("1"), val("NaN")]).is_err());
    assert!(Decimal::parse(&[b'1'; 8192]).is_some());
    Ok(())
}

#[test]
fn decimal_projections_preserve_nulls_and_reject_invalid_database_values() -> Result<(), BuildError>
{
    let page = || Rate::select(PageLimit::new(2).unwrap());
    let mut tx = reader(vec![
        vec![val("1.00"), None],
        vec![val("0.00"), val("-0.0020001")],
    ]);
    let rows = tx
        .pluck(page()?, (Rate::amount()?, Rate::rebate()?.optional()))
        .unwrap();
    assert_eq!(rows[0].0.as_str(), "1.00");
    assert!(rows[0].1.is_none());
    assert_eq!(rows[1].1.as_ref().unwrap().as_str(), "-0.0020001");
    for bad in [
        val("Infinity"),
        val("0.001"),
        None,
        Some(vec![0xff]),
        Some(vec![b'0'; 8193]),
    ] {
        let mut tx = reader(vec![vec![bad]]);
        assert!(tx.pluck(page()?, Rate::amount()?).is_err());
    }
    Ok(())
}

#[test]
fn decimal_aggregates_allow_totals_and_means_outside_input_rule() -> Result<(), BuildError> {
    let page = || Rate::select(PageLimit::new(2).unwrap());
    let amount = Rate::amount()?;
    let mut tx = reader(vec![vec![
        val("1999.97"),
        val("999.985"),
        val("999.98"),
        val("999.99"),
    ]]);
    let values = tx
        .aggregate_all(
            page()?,
            (amount.sum(), amount.avg(), amount.min(), amount.max()),
        )
        .unwrap();
    assert_eq!(
        values,
        (
            Decimal::parse(b"1999.97"),
            Decimal::parse(b"999.985"),
            Decimal::parse(b"999.98"),
            Decimal::parse(b"999.99")
        )
    );
    assert!(reader(vec![vec![val("1000")]])
        .aggregate_all(page()?, amount.max())
        .is_err());
    assert!(reader(vec![vec![val("NaN")]])
        .aggregate_all(page()?, amount.sum())
        .is_err());
    let mut empty = reader(vec![vec![None, None]]);
    assert_eq!(
        empty
            .aggregate_all(page()?, (amount.sum(), amount.avg()))
            .unwrap(),
        (None, None)
    );
    Ok(())
}

model! {
    #[derive(Debug, PartialEq, Eq)]
    struct FileKey("file_keys") {
        id: Uuid,
        previous: Option<Uuid>,
    }
}

const KEY: &str = "00112233-4455-6677-8899-aabbccddeeff";

#[test]
fn uuid_separates_binary_and_canonical_text() {
    let bytes = [
        0, 17, 34, 51, 68, 85, 102, 119, 136, 153, 170, 187, 204, 221, 238, 255,
    ];
    let key = Uuid::from_bytes(bytes);
    assert_eq!(key.as_bytes(), &bytes);
    assert_eq!(key.to_string(), KEY);
    assert_eq!(Uuid::parse(KEY.to_uppercase().as_bytes()), Some(key));
    assert_eq!(Param::Uuid(key).to_bytes(), KEY.as_bytes());
    assert!(Uuid::parse(&bytes).is_none());
    assert!(Uuid::parse(b"abcdefghijklmnop").is_none());
    for value in 0..=255 {
        let value = Uuid::from_bytes([value; 16]);
        assert_eq!(Uuid::parse(value.to_string().as_bytes()), Some(value));
    }
    for index in 0..36 {
        let mut broken = KEY.as_bytes().to_vec();
        broken[index] = if broken[index] == b'-' { b'0' } else { b'-' };
        assert_eq!(Uuid::parse(&broken), None);
        broken[index] = 255;
        assert_eq!(Uuid::parse(&broken), None);
        assert!(Uuid::parse(&KEY.as_bytes()[..index]).is_none());
    }
    for text in [
        KEY.replace('-', ""),
        format!("{{{KEY}}}"),
        format!("{KEY} "),
        KEY.replace('f', "g"),
    ] {
        assert!(Uuid::parse(text.as_bytes()).is_none());
    }
}

#[test]
fn uuid_columns_cast_bind_and_validate_optional_values() -> Result<(), BuildError> {
    let key = FileKey::id()?.cast(KEY.as_bytes()).unwrap();
    let stored = FileKey::from_row(&[val(KEY), None]).unwrap();
    assert_eq!(
        stored,
        FileKey {
            id: key,
            previous: None
        }
    );
    assert!(FileKey::from_row(&[None, None]).is_err());
    assert!(FileKey::from_row(&[val(KEY), val("bad")]).is_err());
    assert!(FileKey::id()?.cast(b"bad").is_err());
    let insert = FileKey::insert()?
        .set(FileKey::id()?, &key)?
        .set_null(FileKey::previous()?)?
        .statement()?;
    assert_eq!(insert.bindings(), &[val(KEY), None]);
    let upper = KEY.to_uppercase();
    let loaded = FileKey::from_row(&[val(KEY), val(&upper)]).unwrap();
    let change = loaded
        .edit(FileKey::id()?)?
        .set(FileKey::previous()?, &key)?;
    assert!(change.into_update().is_none());
    let mut tx = reader(vec![vec![val(KEY), None]]);
    let mut q = FileKey::select(PageLimit::new(1).unwrap())?;
    q.eq(&FileKey::id()?, &key)?;
    assert_eq!(
        tx.pluck(q, (FileKey::id()?, FileKey::previous()?.optional()))
            .unwrap(),
        [(key, None)]
    );
    assert_eq!(tx.bindings[0], KEY.as_bytes());
    Ok(())
}

#[test]
fn uuid_batches_order_by_bytes_and_reject_duplicate_keys() -> Result<(), BuildError> {
    let page = || FileKey::select(PageLimit::new(2).unwrap());
    let nil = Uuid::from_bytes([0; 16]);
    let key = Uuid::parse(KEY.as_bytes()).unwrap();
    let mut batch = page()?.batches(FileKey::id()?, Order::Asc, Some(nil))?;
    let mut tx = reader(vec![vec![val(KEY), None], vec![val(KEY), None]]);
    assert!(matches!(
        tx.next_batch(&mut batch),
        Err(FetchError::InvalidCursor { row: 1 })
    ));
    assert_eq!(batch.last_seen(), Some(nil));
    let mut tx = reader(vec![vec![val(KEY), None]]);
    assert_eq!(tx.next_batch(&mut batch).unwrap().unwrap()[0].id, key);
    assert_eq!(batch.last_seen(), Some(key));
    assert_eq!(tx.bindings[0], nil.to_bind_bytes());
    assert!(matches!(
        page()?.batches(FileKey::previous()?, Order::Asc, None),
        Err(BuildError::NullableCursor)
    ));
    Ok(())
}

model! {
    #[derive(Debug, PartialEq, Eq)]
    struct Hours("hours") {
        day: Date, opens: Time, cutoff: Option<LocalTimestamp> => "deadline",
    }
}

#[test]
fn calendar_and_time_parsers_enforce_their_own_boundaries() {
    for valid in ["0001-01-01", "2000-02-29", "2024-02-29", "9999-12-31"] {
        assert_eq!(Date::parse(valid.as_bytes()).unwrap().to_string(), valid);
    }
    for bad in [
        "",
        "0000-01-01",
        "1900-02-29",
        "2021-02-29",
        "2024-04-31",
        "2024-13-01",
        "2024-00-01",
        "2024-05-00",
        "2024-1-01",
        "2024-01-01Z",
        "infinity",
        "2024-01-0é",
    ] {
        assert_eq!(Date::parse(bad.as_bytes()), None, "{bad}");
    }
    assert_eq!(Date::new(10000, 1, 1), None);
    assert_eq!(Time::new(1, 2, 3, 1_000_000), None);
    for bad in [
        "",
        "12:00",
        "12:00:00+02",
        "12:00:00Z",
        "11:00:00.",
        "12:00:00.1234567",
        "00:00:60",
        "12:60:00",
        "24:00:00.000001",
        "24:00:01",
        "25:00:00",
        "00:00:00.1a",
    ] {
        assert_eq!(Time::parse(bad.as_bytes()), None, "{bad}");
    }
    let end = Time::parse(b"24:00:00").unwrap();
    let day = Date::new(2024, 2, 29).unwrap();
    assert!(Time::new(23, 59, 59, 999999).unwrap() < end);
    assert_eq!(LocalTimestamp::new(day, end), None);
    for bad in [
        "2024-02-29 24:00:00",
        "2024-02-29T00:00:00-03",
        "2024-02-29T00:00:00Z",
        "2024-02-29x00:00:00",
        "2024-02-29",
    ] {
        assert_eq!(LocalTimestamp::parse(bad.as_bytes()), None, "{bad}");
    }
}

#[test]
fn local_calendar_values_keep_precision_and_never_acquire_an_offset() -> Result<(), BuildError> {
    let day = Hours::day()?.cast(b"2024-02-29").unwrap();
    let opens = Hours::opens()?.cast(b"09:00:00.5").unwrap();
    let cutoff = Hours::cutoff()?
        .cast(b"2024-02-29 08:59:59.000001")
        .unwrap();
    assert_eq!(cutoff.date(), day);
    assert!(cutoff.time() < opens);
    assert_eq!(Param::Date(day).to_bytes(), b"2024-02-29");
    assert_eq!(Param::Time(opens).to_bytes(), b"09:00:00.500000");
    assert_eq!(
        Param::LocalTimestamp(cutoff).to_bytes(),
        b"2024-02-29T08:59:59.000001"
    );
    let row = Hours::from_row(&[val("2024-02-29"), val("09:00:00.500"), None]).unwrap();
    assert_eq!(
        row,
        Hours {
            day,
            opens,
            cutoff: None
        }
    );
    let fields = [
        val("2024-02-29"),
        val("09:00:00.5"),
        val("2024-02-29 08:59:59.000001+01"),
    ];
    let raw = Row::new(&fields, 3).unwrap();
    assert_eq!(raw.date(0), Ok(day));
    assert_eq!(raw.time(1), Ok(opens));
    let invalid_zone = RowError::Invalid {
        column: 2,
        code: FieldCode::InvalidValue,
    };
    assert_eq!(raw.local_timestamp(2), Err(invalid_zone));
    assert_eq!(Hours::from_row(&fields), Err(invalid_zone));
    let insert = Hours::insert()?
        .set(Hours::day()?, &day)?
        .set(Hours::opens()?, &opens)?
        .set(Hours::cutoff()?, &cutoff)?
        .statement()?;
    assert_eq!(
        insert.bindings(),
        &[
            val("2024-02-29"),
            val("09:00:00.500000"),
            val("2024-02-29T08:59:59.000001")
        ]
    );
    let mut report = Hours::select(PageLimit::new(2).unwrap())?.group_by(Hours::day()?)?;
    report.having(Hours::opens()?.max().gte(&opens))?;
    let mut tx = reader(vec![vec![
        val("2024-02-29"),
        val("2024-02-29 08:59:59.000001"),
    ]]);
    assert_eq!(
        tx.grouped(report, Hours::cutoff()?.min()).unwrap(),
        [(day, Some(cutoff))]
    );
    assert_eq!(tx.bindings, [opens.to_bind_bytes(), b"2".to_vec()]);
    Ok(())
}

model! {
    #[derive(Debug, PartialEq, Eq)]
    struct Thumbnail("covers") {
        data: Option<Binary>(4) => "preview",
    }
}

#[test]
fn binary_casts_take_raw_bytes_and_only_rows_decode_hex() -> Result<(), BuildError> {
    let column = Thumbnail::data()?;
    let literal = column.cast(br"\x01").unwrap();
    assert_eq!(literal.as_bytes(), br"\x01");
    assert_eq!(Param::Binary(&literal).to_bytes(), br"\x5c783031");
    let payload = column.cast(&[0, 255, 39, 92]).unwrap();
    let insert = Thumbnail::insert()?.set(column, &payload)?.statement()?;
    assert_eq!(insert.bindings(), &[val(r"\x00ff275c")]);
    assert!(!insert.sql().contains("00ff275c"));
    let row = |input| Thumbnail::from_row(&[input]);
    assert_eq!(row(None).unwrap().data, None);
    assert_eq!(row(val(r"\x")).unwrap().data.unwrap().as_bytes(), b"");
    assert_eq!(row(val(r"\x00FF275c")).unwrap().data, Some(payload));
    let mut tx = reader(vec![vec![val(r"\x5c783031")], vec![val(r"\x")], vec![None]]);
    let query = Thumbnail::select(PageLimit::new(3).unwrap())?;
    let values = tx.pluck(query, column.optional()).unwrap();
    assert_eq!(
        values,
        [Some(literal), Some(Binary::new(b"").unwrap()), None]
    );
    for invalid in ["", "abc", r"\Xff", r"\x0", r"\xGG", r"\x01  02", r"\\x00"] {
        assert_eq!(
            row(val(invalid)),
            Err(RowError::Invalid {
                column: 0,
                code: FieldCode::InvalidValue
            })
        );
    }
    let too_long = Binary::new(b"12345").unwrap();
    assert_eq!(
        column.cast(too_long.as_bytes()).unwrap_err().code,
        FieldCode::TooLong
    );
    assert!(matches!(
        Thumbnail::insert()?.set(column, &too_long),
        Err(BuildError::InvalidValue {
            column: "preview",
            code: FieldCode::TooLong
        })
    ));
    assert_eq!(
        row(val(r"\x0001020304")),
        Err(RowError::Invalid {
            column: 0,
            code: FieldCode::TooLong
        })
    );
    let mut tx = reader(vec![vec![val(r"\x0001020304")]]);
    assert!(tx
        .pluck(
            Thumbnail::select(PageLimit::new(1).unwrap())?,
            column.optional()
        )
        .is_err());
    Ok(())
}

#[test]
fn binary_round_trip_fits_the_wire_parameter_limit() {
    let bytes = (0..4095).map(|i| (i % 256) as u8).collect::<Vec<_>>();
    let payload = Binary::new(&bytes).unwrap();
    let bind = payload.to_bind_bytes();
    assert_eq!(bind.len(), 8192);
    assert!(bind.is_ascii() && !bind.contains(&0));
    let fields = [Some(bind), None];
    let row = Row::new(&fields, 2).unwrap();
    assert_eq!(row.binary(0, 4095), Ok(payload));
    assert_eq!(row.binary(1, 4095), Err(RowError::Null { column: 1 }));
    assert_eq!(Binary::new(&[0; 4096]), Err(FieldCode::TooLong));
    assert!(!format!("{:?}", Binary::new(b"secret").unwrap()).contains("secret"));
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Code(Id);

impl CastValue for Code {
    fn cast_bytes(input: &[u8]) -> Result<Self, FieldCode> {
        Self::decode_bytes(input.strip_prefix(b"#").ok_or(FieldCode::InvalidValue)?)
    }

    fn decode_bytes(stored: &[u8]) -> Result<Self, FieldCode> {
        Id::cast_bytes(stored).map(Self)
    }
}

impl BindValue for Code {
    fn to_bind_bytes(&self) -> Vec<u8> {
        self.0.to_bind_bytes()
    }
}
impl CustomField for Code {}

model! {
    #[derive(Debug, PartialEq, Eq)]
    struct Parcel("parcels") {
        id: Id,
        #[validate(|code: &Code| if code.0.get() < 10 { Ok(()) } else { Err(FieldCode::NotIncluded) })]
        room: Option<Code> => "room_number",
    }
}

#[test]
fn custom_fields_separate_external_input_from_database_values() -> Result<(), BuildError> {
    let room = Parcel::room()?;
    let code = room.cast(b"#7").unwrap();
    assert_eq!(room.cast(b"7").unwrap_err().code, FieldCode::InvalidValue);
    assert_eq!(room.cast(b"#10").unwrap_err().code, FieldCode::NotIncluded);
    let fields = [val("1"), val("7")];
    let row = Row::new(&fields, 2).unwrap();
    assert_eq!(row.custom::<Code>(1).unwrap(), code);
    let parcel = Parcel::from_row(&fields).unwrap();
    assert_eq!(parcel.room.as_ref(), Some(&code));
    assert!(parcel
        .edit(Parcel::id()?)?
        .set(room, &code)?
        .into_update()
        .is_none());
    let moved = parcel
        .edit(Parcel::id()?)?
        .set(room, &room.cast(b"#8").unwrap())?
        .into_update()
        .unwrap()
        .statement()?;
    assert_eq!(moved.bindings(), &[val("8"), val("1")]);
    assert_eq!(Parcel::from_row(&[val("1"), None]).unwrap().room, None);
    let mut q = Parcel::select(PageLimit::new(2).unwrap())?;
    q.eq(&room, &code)?;
    let mut tx = reader(vec![vec![val("7")], vec![None]]);
    assert_eq!(tx.pluck(q, room.optional()).unwrap(), [Some(code), None]);
    assert_eq!(tx.bindings, [b"7".to_vec(), b"2".to_vec()]);
    for (bad, why) in [("#7", FieldCode::InvalidId), ("10", FieldCode::NotIncluded)] {
        assert_eq!(
            Parcel::from_row(&[val("1"), val(bad)]),
            Err(RowError::Invalid {
                column: 1,
                code: why
            })
        );
        let mut tx = reader(vec![vec![val(bad)]]);
        assert!(tx
            .pluck(Parcel::select(PageLimit::new(1).unwrap())?, room.optional())
            .is_err());
    }
    Ok(())
}

db_enum! {
    pub enum Stage {
        Queued => "waiting",
        InTransit => "on route",
        Held => "owner's hold",
    }
}
db_enum! {
    pub enum Speed: i64 { Economy => -2, Standard => 0, Express => 90 }
}
model! {
    #[derive(Debug, PartialEq, Eq)]
    struct Delivery("deliveries") {
        id: Id,
        stage: Stage => "state",
        speed: Option<Speed>,
    }
}

#[test]
fn mapped_enums_bind_labels_and_codes_independent_of_declaration_order() -> Result<(), BuildError> {
    assert_eq!(Stage::LABELS, &["waiting", "on route", "owner's hold"]);
    assert_eq!(Speed::CODES, &[-2, 0, 90]);
    for &value in Stage::VALUES {
        assert_eq!(Stage::from_label(value.as_str()), Some(value));
        assert_eq!(
            Delivery::stage()?.cast(&value.to_bind_bytes()).unwrap(),
            value
        );
    }
    for &value in Speed::VALUES {
        assert_eq!(Speed::from_i64(value.as_i64()), Some(value));
        assert_eq!(
            Delivery::speed()?.cast(&value.to_bind_bytes()).unwrap(),
            value
        );
    }
    let id = Id::new(7).unwrap();
    let row = Delivery::from_row(&[val("7"), val("on route"), None]).unwrap();
    assert_eq!(
        row,
        Delivery {
            id,
            stage: Stage::InTransit,
            speed: None
        }
    );
    let saved = Delivery::insert()?
        .set(Delivery::id()?, &id)?
        .set(Delivery::stage()?, &Stage::Held)?
        .set(Delivery::speed()?, &Speed::Economy)?
        .statement()?;
    assert!(!saved.sql().contains("owner"));
    assert_eq!(
        saved.bindings(),
        &[val("7"), val("owner's hold"), val("-2")]
    );
    let mut tx = reader(vec![vec![val("waiting"), val("90")]]);
    let mut query = Delivery::select(PageLimit::new(1).unwrap())?;
    query.eq(&Delivery::stage()?, &Stage::Queued)?;
    let fields = (Delivery::stage()?, Delivery::speed()?.optional());
    assert_eq!(
        tx.pluck(query, fields).unwrap(),
        [(Stage::Queued, Some(Speed::Express))]
    );
    assert_eq!(tx.bindings, [b"waiting".to_vec(), b"1".to_vec()]);
    let mut tx = reader(vec![vec![val("on route"), val("1")]]);
    let report = Delivery::select(PageLimit::new(1).unwrap())?.group_by(Delivery::stage()?)?;
    assert_eq!(
        tx.grouped(report, count_rows()).unwrap(),
        [(Stage::InTransit, 1)]
    );
    Ok(())
}

#[test]
fn mapped_enums_reject_unrecognized_inputs_and_rows() -> Result<(), BuildError> {
    for wrong in ["Waiting", "waiting ", "Queued", "other"] {
        assert_eq!(
            Delivery::stage()?.cast(wrong.as_bytes()).unwrap_err(),
            FieldError {
                field: "stage",
                code: FieldCode::NotIncluded
            }
        );
        assert_eq!(
            Delivery::from_row(&[val("7"), val(wrong), None]),
            Err(RowError::Invalid {
                column: 1,
                code: FieldCode::NotIncluded
            })
        );
    }
    for bad in [
        "+90",
        "090",
        "-0",
        "90 ",
        "Express",
        "1",
        "9223372036854775808",
    ] {
        assert!(Delivery::speed()?.cast(bad.as_bytes()).is_err());
        assert!(Delivery::from_row(&[val("1"), val("waiting"), val(bad)]).is_err());
    }
    let mut tx = reader(vec![vec![val("99")]]);
    assert!(tx
        .pluck(
            Delivery::select(PageLimit::new(1).unwrap())?,
            Delivery::speed()?.optional()
        )
        .is_err());
    Ok(())
}

model! {
    #[derive(Debug, PartialEq, Eq)]
    struct Route("routes") {
        id: Id,
        labels: PgArray<String>,
        visits: Option<PgArray<i64>> => "room_grid",
    }
}

#[test]
fn arrays_preserve_dimensions_nulls_and_text_boundaries() -> Result<(), BuildError> {
    let labels = Route::labels()?
        .cast(br#"{"","NULL",NULL,"a,\"b","\\","{x}"," a "}"#)
        .unwrap();
    assert_eq!(labels.bounds(), &[(1, 7)]);
    assert_eq!(labels.get(&[1]), Some(&Some(String::new())));
    assert_eq!(labels.get(&[2]), Some(&Some("NULL".to_owned())));
    assert_eq!(labels.get(&[3]), Some(&None));
    assert_eq!(labels.get(&[4]), Some(&Some("a,\"b".to_owned())));
    assert_eq!(labels.get(&[5]), Some(&Some("\\".to_owned())));
    assert_eq!(labels.get(&[8]), None);
    assert_eq!(Route::labels()?.cast(&labels.to_bind_bytes()), Ok(labels));
    let grid = Route::visits()?
        .cast(b"[0:1][-2:-1]={{1,2},{NULL,4}}")
        .unwrap();
    assert_eq!(grid.bounds(), &[(0, 1), (-2, -1)]);
    assert_eq!(grid.get(&[1, -2]), Some(&None));
    assert_eq!(grid.get(&[0, -1]), Some(&Some(2)));
    assert_eq!(grid.get(&[1]), None);
    assert_eq!(grid.get(&[1, 0]), None);
    let row = Route::from_row(&[val("1"), val("{}"), Some(grid.to_bind_bytes())]).unwrap();
    assert_eq!(row.visits, Some(grid));
    assert!(row.labels.elements().is_empty());
    assert_eq!(row.labels.get(&[]), None);
    let mut tx = reader(vec![vec![None], vec![val("{}")], vec![val("{NULL}")]]);
    let values = tx
        .pluck(
            Route::select(PageLimit::new(3).unwrap())?,
            Route::visits()?.optional(),
        )
        .unwrap();
    assert_eq!(
        values,
        [
            None,
            Some(PgArray::new(vec![]).unwrap()),
            Some(PgArray::new(vec![None]).unwrap())
        ]
    );
    Ok(())
}

#[test]
fn arrays_reject_ambiguous_or_oversized_representations() {
    for bad in [
        "",
        "a",
        "{",
        "}",
        "{{}}",
        "{,}",
        "{1,}",
        "{,1}",
        "{a b}",
        "{a\"b}",
        r#"{"unterminated}"#,
        r#"{a\}"#,
        r#"{"a"x}"#,
        "{a}{b}",
        "{a}\n",
        "{{1},{1,2}}",
        "{1,{2}}",
        "{{1},2}",
        "{{1},{{2}}}",
        "{{{{{{{1}}}}}}}",
        "[0:0]{x}",
        "[1:1]={}",
        "[0:1]={a}",
        "[0:0][2:2]={a}",
        "[1:2]={{1,2}}",
        "[2:1]={1}",
        "[-2147483649:1]={a}",
        "[2147483647:2147483647]={a}",
        "[1:2147483648]={a}",
        "[-2147483648:2147483646][-1:1]={x}",
        "{a\0b}",
    ] {
        assert!(
            PgArray::<String>::decode_bytes(bad.as_bytes()).is_err(),
            "{bad}"
        );
    }
    assert!(PgArray::<String>::decode_bytes(b"{\xff}").is_err());
    assert!(PgArray::<i64>::cast_bytes(b"{1,abc}").is_err());
    assert!(PgArray::<i64>::with_bounds(&[(0, 0)], vec![]).is_err());
    assert!(PgArray::<i64>::with_bounds(&[(1, 1); 7], vec![Some(1)]).is_err());
    assert!(PgArray::<i64>::with_bounds(&[(i32::MIN, 0); 6], vec![Some(1)]).is_err());
    let valid = PgArray::from_values(vec!["a".repeat(8190)]).unwrap();
    assert_eq!(valid.to_bind_bytes().len(), 8192);
    assert_eq!(
        PgArray::from_values(vec!["a".repeat(8191)]),
        Err(FieldCode::TooLong)
    );
    assert_eq!(
        PgArray::from_values(vec!["\\".repeat(4095)]),
        Err(FieldCode::TooLong)
    );
    assert_eq!(
        PgArray::<String>::decode_bytes(&[b'x'; 8193]),
        Err(FieldCode::TooLong)
    );
    assert!(PgArray::from_values(vec![String::from("a\0b")]).is_err());
    assert!(!format!("{valid:?}").contains("aaa"));
}

#[test]
fn arrays_preserve_element_codecs_and_bind_predicates_separately() -> Result<(), BuildError> {
    let a = PgArray::<Code>::cast_bytes(b"{#7,#8}").unwrap();
    assert_eq!(a.to_bind_bytes(), b"{7,8}");
    assert_eq!(PgArray::<Code>::decode_bytes(b"{7,8}"), Ok(a));
    assert!(PgArray::<Code>::decode_bytes(b"{#7,#8}").is_err());
    let b = PgArray::from_values(vec![Binary::new(&[0, 255, 39]).unwrap()]).unwrap();
    assert_eq!(PgArray::<Binary>::decode_bytes(&b.to_bind_bytes()), Ok(b));
    let raw = br#"{null,"NULL",nu\ll,a\,b,"",a\ b}"#;
    let items = PgArray::<String>::decode_bytes(raw).unwrap();
    assert_eq!(
        items.elements(),
        &[
            None,
            Some("NULL".into()),
            Some("null".into()),
            Some("a,b".into()),
            Some("".into()),
            Some("a b".into())
        ]
    );
    let six = PgArray::<i64>::decode_bytes(b"{{{{{{-1}}}}}}").unwrap();
    assert_eq!(six.get(&[1; 6]), Some(&Some(-1)));
    let first = PgArray::from_values(vec!["$1,'quoted'".to_owned()]).unwrap();
    let next = PgArray::from_values(vec![1_i64, 2]).unwrap();
    let mut query = Route::select(PageLimit::new(1).unwrap())?;
    query.filter(
        Route::labels()?
            .contains(&first)
            .or(Route::visits()?.overlaps(&next))?,
    )?;
    query.filter(Route::visits()?.contained_by(&next))?;
    assert!(query
        .sql()
        .contains(r#"("labels" @> $1 OR "room_grid" && $2) AND "room_grid" <@ $3"#));
    assert!(!query.sql().contains("quoted"));
    assert_eq!(
        query.bind_values(),
        [
            first.to_bind_bytes(),
            next.to_bind_bytes(),
            next.to_bind_bytes(),
            b"1".to_vec()
        ]
    );
    Ok(())
}

db_enum! { pub enum BadLabel { Blank => "  " } }
model! { struct BadMapping("bad_map") { bad: Option<BadLabel> } }

#[test]
fn invalid_enum_metadata_fails_before_building_a_query() {
    let expected = BuildError::InvalidFieldType { field: "bad" };
    assert_eq!(BadMapping::bad().err(), Some(expected));
    assert_eq!(BadMapping::table().err(), Some(expected));
    assert!(BadLabel::from_label("  ").is_none());
    assert!(PgArray::from_values(vec![BadLabel::Blank]).is_err());
    assert!(BadMapping::from_row(&[val("  ")]).is_err());
}

model! {
    struct Catalog("catalogs") {
        id: Id,
        name: Text(32),
    }
}
associations! {
    has_many Catalog::quotes(id) => Quote::catalog(retired?);
    has_many Quote::older(id) => Quote::successor(retired?);
}

#[test]
fn joined_groups_preserve_aliases_scope_having_and_group_limit() -> Result<(), BuildError> {
    let mut scope = Catalog::select(PageLimit::new(1).unwrap())?;
    scope.gt(&Catalog::id()?, &Id::new(3).unwrap())?;
    let mut join = scope.left_join(Catalog::quotes()?)?;
    join.on(Quote::label()?.eq(&Text::parse(b"A'$1", 4).unwrap()))?;
    let mut groups = join.group_by((Catalog::id()?, Catalog::name()?))?;
    groups
        .having(Quote::id()?.count().gte(&2))?
        .having(Quote::price()?.sum().gt(&-30))?
        .order_by(Quote::price()?.sum(), Order::Desc)?;
    let mut tx = reader(vec![vec![
        val("4"),
        val("A"),
        val("12"),
        val("-20"),
        val("1"),
    ]]);
    let rows = tx
        .grouped(
            groups,
            (
                Quote::id()?.count(),
                Quote::price()?.sum(),
                Quote::label()?.count_distinct(),
            ),
        )
        .unwrap();
    assert_eq!(
        rows,
        [(
            (Id::new(4).unwrap(), Text::parse(b"A", 32).unwrap()),
            (12, Some(-20), 1)
        )]
    );
    let expected = concat!(
        r#"SELECT l."id", l."name", COUNT(r."id"), SUM(r."price"), COUNT(DISTINCT r."sku") "#,
        r#"FROM "public"."catalogs" AS l LEFT JOIN "public"."quotes" AS r "#,
        r#"ON l."id" = r."retired_in" AND r."sku" = $1 WHERE l."id" > $2 "#,
        r#"GROUP BY l."id", l."name" HAVING COUNT(r."id") >= $3 AND SUM(r."price") > $4 "#,
        r#"ORDER BY SUM(r."price") DESC, l."id" ASC, l."name" ASC LIMIT $5"#
    );
    assert_eq!(tx.sql, expected);
    assert_eq!(
        tx.bindings,
        [
            b"A'$1".to_vec(),
            b"3".to_vec(),
            b"2".to_vec(),
            b"-30".to_vec(),
            b"1".to_vec()
        ]
    );
    assert_eq!(tx.cap, 1);
    Ok(())
}

#[test]
fn joined_groups_count_matched_children_and_preserve_nullable_results() -> Result<(), BuildError> {
    let mut tx = reader(vec![vec![None, val("1"), val("0"), None]]);
    let mut scope = base(2);
    scope.order_by(&Quote::retired()?, Order::Desc)?;
    let groups = scope
        .left_join(Quote::older()?)?
        .group_by(Quote::retired()?.optional())?;
    let rows = tx
        .grouped(
            groups,
            (count_rows(), Quote::id()?.count(), Quote::price()?.min()),
        )
        .unwrap();
    assert_eq!(rows, [(None, (1, 0, None))]);
    assert_eq!(
        tx.sql,
        concat!(
            r#"SELECT l."retired_in", COUNT(*), COUNT(r."id"), MIN(r."price") "#,
            r#"FROM "public"."quotes" AS l LEFT JOIN "public"."quotes" AS r "#,
            r#"ON l."id" = r."retired_in" GROUP BY l."retired_in" ORDER BY l."retired_in" DESC LIMIT $1"#
        )
    );
    Ok(())
}

#[test]
fn joined_groups_share_filter_room_and_reject_ungrouped_fields() -> Result<(), BuildError> {
    let mut scope = base(1);
    scope.order_by(&Quote::label()?, Order::Asc)?;
    assert_eq!(
        scope
            .inner_join(Quote::older()?)?
            .group_by(Quote::id()?)
            .err(),
        Some(BuildError::UngroupedOrder)
    );
    let mut join = base(1).left_join(Quote::older()?)?;
    join.order_by(&Quote::id()?, Order::Desc)?;
    assert_eq!(
        join.group_by(Quote::id()?).err(),
        Some(BuildError::UngroupedOrder)
    );
    let id = Id::new(1).unwrap();
    let mut scope = Catalog::select(PageLimit::new(1).unwrap())?;
    scope.eq(&Catalog::id()?, &id)?;
    let mut join = scope.inner_join(Catalog::quotes()?)?;
    join.on(Quote::id()?.is_in(&[id; 13])?)?;
    let mut report = join.group_by(Catalog::id()?)?;
    let bad = || Column::<Quote, Id>::new("name").unwrap().count();
    assert_eq!(
        report.having(bad().gt(&1)).err(),
        Some(BuildError::UnknownColumn)
    );
    assert_eq!(
        report.order_by(bad(), Order::Desc).err(),
        Some(BuildError::UnknownColumn)
    );
    report.having(count_rows().gt(&0))?;
    assert_eq!(
        report.having(count_rows().gt(&1)).err(),
        Some(BuildError::TooManyBindings)
    );
    let mut tx = reader(vec![]);
    assert!(tx
        .grouped(report, Quote::price()?.min())
        .unwrap()
        .is_empty());
    assert!(tx.sql.contains(" INNER JOIN "));
    assert!(tx
        .sql
        .ends_with(r#"HAVING COUNT(*) > $15 ORDER BY l."id" ASC LIMIT $16"#));
    assert_eq!(tx.bindings.len(), 16);
    Ok(())
}

#[test]
fn joined_groups_reject_bad_measures_and_malformed_results() -> Result<(), BuildError> {
    let group = || {
        Catalog::select(PageLimit::new(1).unwrap())?
            .left_join(Catalog::quotes()?)?
            .group_by(Catalog::id()?)
    };
    let mut tx = reader(vec![]);
    assert_eq!(
        tx.grouped(group()?, Column::<Quote, Id>::new("name")?.count()),
        Err(FetchError::Build(BuildError::UnknownColumn))
    );
    assert!(tx.sql.is_empty());
    assert_eq!(
        reader(vec![vec![]; 2]).grouped(group()?, count_rows()),
        Err(FetchError::TooManyRows {
            limit: 1,
            actual: 2
        })
    );
    for (raw, error) in [
        (
            vec![val("1")],
            RowError::FieldCount {
                expected: 2,
                actual: 1,
            },
        ),
        (vec![val("1"), None], RowError::Null { column: 1 }),
        (
            vec![val("1"), val("-1")],
            RowError::Invalid {
                column: 1,
                code: FieldCode::InvalidValue,
            },
        ),
    ] {
        assert_eq!(
            reader(vec![raw]).grouped(group()?, Quote::id()?.count()),
            Err(FetchError::Decode { row: 0, error })
        );
    }
    Ok(())
}

#[test]
fn joined_groups_budget_on_terms_even_without_bindings() -> Result<(), BuildError> {
    let mut join = base(1).left_join(Quote::older()?)?;
    for _ in 0..63 {
        join.on(Quote::retired()?.is_not_null())?;
    }
    let mut groups = join.group_by(Quote::id()?)?;
    groups.having(count_rows().gt(&0))?;
    assert_eq!(
        groups.having(count_rows().gt(&1)).err(),
        Some(BuildError::TooManyFilters)
    );
    for _ in 0..8 {
        groups.order_by(Quote::price()?.max(), Order::Asc)?;
    }
    assert_eq!(
        groups.order_by(count_rows(), Order::Desc).err(),
        Some(BuildError::TooManyOrderings)
    );
    Ok(())
}
