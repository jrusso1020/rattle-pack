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
