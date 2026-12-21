use super::*;
use std::ops::Bound::{Excluded, Included, Unbounded};

#[test]
fn discrete_ranges_are_canonical_before_a_write() {
    let r = PgRange::new(Excluded(3_i64), Included(8)).unwrap();
    assert_eq!(r.to_bind_bytes(), b"[4,9)");
    assert_eq!(r, PgRange::half_open(4, 9).unwrap());
    assert!(r.contains(&4));
    assert!(!r.contains(&9));
    assert_eq!(r.bounds(), Some((&Included(4), &Excluded(9))));
    assert_eq!(PgRange::<i32>::parse(b"(3,4)").unwrap(), PgRange::empty());
    assert_eq!(
        PgRange::<i32>::parse(b"[4,4]").unwrap().to_bind_bytes(),
        b"[4,5)"
    );
    assert!(PgRange::<i64>::parse(b"[5,4]").is_err());
    assert!(PgRange::new(Unbounded, Included(i32::MAX)).is_err());
    assert!(PgRange::new(Excluded(i64::MAX), Unbounded).is_err());
    assert!(PgRange::half_open(i64::MAX, i64::MAX).unwrap().is_empty());
    assert_eq!(PgRange::<i64>::parse(b"[,]"), Ok(PgRange::unbounded()));
    assert_eq!(
        PgRange::<i64>::parse(b"(,1]").unwrap().to_bind_bytes(),
        b"(,2)"
    );
    for (source, canonical) in [
        ("(2024-02-28,2024-02-29]", "[2024-02-29,2024-03-01)"),
        ("[2023-12-31,2023-12-31]", "[2023-12-31,2024-01-01)"),
        ("(1900-02-28,)", "[1900-03-01,)"),
    ] {
        let r = PgRange::<Date>::parse(source.as_bytes()).unwrap();
        assert_eq!(r.to_bind_bytes(), canonical.as_bytes());
    }
    assert!(PgRange::<Date>::parse(b"(9999-12-31,)").is_err());
}

#[test]
fn continuous_ranges_keep_exact_boundaries() {
    let r = PgRange::<Decimal>::parse(b"(-9.101,-9.1009999]").unwrap();
    assert!(r.contains(&Decimal::parse(b"-9.10099990").unwrap()));
    assert!(!r.contains(&Decimal::parse(b"-9.101").unwrap()));
    assert_eq!(r.to_bind_bytes(), b"(-9.101,-9.1009999]");
    assert!(PgRange::<Decimal>::parse(b"(-0,0.000]").unwrap().is_empty());
    assert!(!PgRange::<Decimal>::parse(b"[1,1.00]").unwrap().is_empty());
    assert!(PgRange::<Decimal>::parse(b"[10,9.999]").is_err());
    let r = PgRange::<Timestamp>::parse(
        br#"("2024-02-29 08:30:00-03:30","2024-02-29 17:45:00.000001+05:45"]"#,
    )
    .unwrap();
    assert!(!r.is_empty());
    assert_eq!(PgRange::<Timestamp>::parse(&r.to_bind_bytes()), Ok(r));
    let local = PgRange::<LocalTimestamp>::parse(br#"["2024-02-29 12:00:00",)"#).unwrap();
    assert_eq!(local.to_bind_bytes(), b"[2024-02-29T12:00:00.000000,)");
}

model! {
    struct Special("specials") {
        id: Id,
        prices: PgRange<Decimal>,
        active: Option<PgRange<Date>> => "valid_dates",
    }
}

#[test]
fn nullable_ranges_bind_and_skip_equivalent_edits() -> Result<(), BuildError> {
    let row = |active: Option<&str>| {
        Special::from_row(&[
            Some(b"1".to_vec()),
            Some(b"(,10.00]".to_vec()),
            active.map(|s| s.as_bytes().to_vec()),
        ])
    };
    let current = row(Some("[2024-02-28,2024-03-01)")).unwrap();
    let dates = Special::active()?;
    let same = dates.cast(b"[2024-02-28,2024-02-29]").unwrap();
    assert!(current
        .edit(Special::id()?)?
        .set(dates, &same)?
        .into_update()
        .is_none());
    assert!(current.prices.contains(&Decimal::parse(b"10").unwrap()));
    assert_eq!(row(None).unwrap().active, None);
    assert_eq!(row(Some("empty")).unwrap().active, Some(PgRange::empty()));
    assert_eq!(row(Some("(,)")).unwrap().active, Some(PgRange::unbounded()));
    assert_eq!(
        row(Some("[2024-02-30,)")).err(),
        Some(RowError::Invalid {
            column: 2,
            code: FieldCode::InvalidValue
        })
    );
    let mut query = Special::select(PageLimit::new(2).unwrap())?;
    let start = Date::new(2024, 2, 28).unwrap();
    query.filter(dates.contains_value(&start).or(dates.is_null())?)?;
    query.filter(Special::prices()?.contains_value(&Decimal::parse(b"1.50").unwrap()))?;
    query.filter(dates.adjacent(&same).or(dates.overlaps(&same))?)?;
    let sql = query.sql();
    assert!(sql.contains(r#"("valid_dates" @> $1::date OR "valid_dates" IS NULL)"#));
    assert!(sql.contains(r#""prices" @> $2::numeric"#));
    assert!(sql.contains(r#"("valid_dates" -|- $3 OR "valid_dates" && $4)"#));
    assert_eq!(
        query.bind_values(),
        [
            start.to_bind_bytes(),
            b"1.50".to_vec(),
            same.to_bind_bytes(),
            same.to_bind_bytes(),
            b"2".to_vec()
        ]
    );
    Ok(())
}

#[test]
fn ranges_reject_invalid_bounds_before_sql() {
    for invalid in [
        "",
        "Empty",
        "empty ",
        "NULL",
        "[1]",
        "[1,1,1)",
        "[1,2)x",
        "[-,5)",
        "[2, 4)",
        "[,]extra",
        "[2147483648,)",
        "(,-2147483649]",
        r#"["",9)"#,
        r#"["1,9)"#,
        r#"["1"",9)"#,
        "(1,\0)",
    ] {
        assert!(
            PgRange::<i32>::parse(invalid.as_bytes()).is_err(),
            "{invalid}"
        );
    }
    assert!(PgRange::<Timestamp>::parse(b"(-infinity,infinity)").is_err());
    assert!(PgRange::<i64>::parse(&[b'1'; 8193]).is_err());
    let limit = Decimal::parse(&[b'2'; 8189]).unwrap();
    assert!(PgRange::new(Included(limit), Unbounded).is_ok());
    let too_long = Decimal::parse(&[b'1'; 8190]).unwrap();
    assert_eq!(
        PgRange::new(Unbounded, Excluded(too_long)),
        Err(FieldCode::TooLong)
    );
    assert!(!PgRange::<i64>::empty().contains(&0));
    assert!(PgRange::<i64>::unbounded().contains(&i64::MAX));
    assert_eq!(PgRange::<i64>::empty().bounds(), None);
}

#[test]
fn exact_decimal_order_is_consistent_with_equality() {
    let ordered = [
        "-11.1",
        "-2",
        "-1.10001",
        "-1.1",
        "-1.02",
        "-0.0001",
        "-0.0",
        "0.01",
        "0.1001",
        "2.1",
        "10",
        "9007199254740992",
        "9007199254740993",
    ];
    for (i, a) in ordered.iter().enumerate() {
        for (j, b) in ordered.iter().enumerate() {
            let a = Decimal::parse(a.as_bytes()).unwrap();
            let b = Decimal::parse(b.as_bytes()).unwrap();
            assert_eq!(a.cmp(&b), i.cmp(&j));
        }
    }
    assert_eq!(
        Decimal::parse(b"0001.20").cmp(&Decimal::parse(b"1.2")),
        std::cmp::Ordering::Equal
    );
}

#[test]
fn range_schemas_and_point_predicates_agree_on_types() {
    use schema::{Change, Kind, RangeType};
    let table = schema::Table::new("periods")
        .add("units", Kind::Range(RangeType::Integer))
        .add("serials", Kind::Range(RangeType::BigInt))
        .add("prices", Kind::Range(RangeType::Decimal))
        .add("days", Kind::Range(RangeType::Date))
        .add("hours", Kind::Range(RangeType::LocalTimestamp))
        .add("instants", Kind::Range(RangeType::Timestamp));
    let migration =
        Migration::schema(1, "periods", PostgresSchema, &[Change::CreateTable(table)]).unwrap();
    for expected in [
        "units int4range",
        "serials int8range",
        "prices numrange",
        "days daterange",
        "hours tsrange",
        "instants tstzrange",
    ] {
        assert!(migration.sql().contains(&format!("{expected} NOT NULL")));
    }
    fn point<T: RangeElement>(v: T, sql: &str) {
        let mut q = Special::select(PageLimit::new(1).unwrap()).unwrap();
        let field = Column::<Special, PgRange<T>>::new("prices").unwrap();
        q.filter(field.contains_value(&v)).unwrap();
        assert!(q.sql().contains(&format!(" @> $1::{sql} LIMIT")));
        assert_eq!(q.bind_values()[0], v.to_bind_bytes());
    }
    point(4_i32, "integer");
    point(4_i64, "bigint");
    point(Decimal::parse(b"0.12").unwrap(), "numeric");
    point(Date::new(2024, 2, 29).unwrap(), "date");
    point(
        LocalTimestamp::parse(b"2024-02-29T09:00:00").unwrap(),
        "timestamp",
    );
    point(Timestamp::from_unix_micros(0).unwrap(), "timestamptz");
}
