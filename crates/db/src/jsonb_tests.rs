use super::*;

#[test]
fn jsonb_round_trips_exact_values_and_resolves_object_keys() {
    let raw = br#" { "b":true,"a":[null, -0,9.007199254740993e15, 2.5E-4, -103e+2],"\u0062":"\ud83d\ude80\n\u0001\/\\\"\b\f\r\t"} "#;
    let value = Jsonb::parse(raw).unwrap();
    let items = value.get("a").unwrap().as_array().unwrap();
    assert!(items[0].is_null());
    assert_eq!(items[1], Jsonb::integer(0));
    assert_eq!(items[2], Jsonb::integer(9007199254740993));
    assert_eq!(items[3].as_number().unwrap().as_str(), "0.00025");
    assert_eq!(items[4], Jsonb::integer(-10300));
    assert_eq!(
        value.get("b").unwrap().as_str(),
        Some("🚀\n\x01/\\\"\x08\x0c\r\t")
    );
    assert_eq!(value.get("missing"), None);
    assert_eq!(value.as_object().unwrap().len(), 2);
    assert_eq!(Jsonb::decode_bytes(&value.to_bind_bytes()), Ok(value));
    let typed = Jsonb::object([
        ("z", Jsonb::boolean(false)),
        ("a", Jsonb::number(Decimal::parse(b"0001.20").unwrap())),
    ])
    .unwrap();
    assert_eq!(typed.get("z").unwrap().as_bool(), Some(false));
    assert_eq!(typed, Jsonb::parse(br#"{"z":false,"a":1.2}"#).unwrap());
    assert_eq!(typed, Jsonb::parse(&typed.to_bind_bytes()).unwrap());
    assert!(!format!("{typed:?}").contains("false"));
}

#[test]
fn jsonb_rejects_invalid_tokens_surrogates_and_number_expansion() {
    for bad in [
        "",
        " ",
        "\u{b}null",
        "NULL",
        "falsex",
        "true null",
        "NaN",
        "Infinity",
        "01",
        "-01",
        "+1",
        "-.2",
        "0.",
        "1e",
        "1E+-1",
        "-",
        "1e9999999999",
        "1e-999999999",
        "(1)",
        "[1,]",
        "[true false]",
        "{a:0}",
        r#"{"a":}"#,
        r#"{"a":null,}"#,
        r#"{"x" 1}"#,
        "\"a\n\"",
        "\"\0\"",
        r#""\u0000""#,
        r#""\x22""#,
        r#""\uZZ00""#,
        r#""\uD800""#,
        r#""\udfff""#,
        r#""\ud800\u0020""#,
        r#""\u123""#,
        r#""x\""#,
    ] {
        assert!(Jsonb::parse(bad.as_bytes()).is_err(), "{bad:?}");
    }
    assert!(Jsonb::parse(b"\"\xff\"").is_err());
    assert!(Jsonb::string("a\0").is_err());
    assert!(Jsonb::object([("\0", Jsonb::null())]).is_err());
    assert!(Jsonb::parse(&[b'9'; 8193]).is_err());
    assert_eq!(
        Jsonb::string(&"x".repeat(8190))
            .unwrap()
            .to_bind_bytes()
            .len(),
        8192
    );
    assert_eq!(Jsonb::string(&"x".repeat(8191)), Err(FieldCode::TooLong));
    assert_eq!(Jsonb::string(&"\n".repeat(4096)), Err(FieldCode::TooLong));
    assert_eq!(Jsonb::parse(b"1e8191").unwrap().to_bind_bytes().len(), 8192);
    assert!(Jsonb::parse(b"1e8192").is_err());
    let mut nested = Jsonb::null();
    for _ in 0..32 {
        nested = Jsonb::array(vec![nested]).unwrap();
    }
    let encoded = nested.to_bind_bytes();
    assert_eq!(Jsonb::parse(&encoded).unwrap(), nested);
    assert!(Jsonb::array(vec![nested]).is_err());
    assert!(Jsonb::parse(&[b'['; 8192]).is_err());
}

model! {
    struct Reading("readings") {
        id: Id,
        #[validate(require_object)]
        body: Jsonb,
        extra: Option<Jsonb> => "metadata",
    }
}

fn require_object(value: &Jsonb) -> Result<(), FieldCode> {
    value.as_object().map(|_| ()).ok_or(FieldCode::InvalidValue)
}

#[test]
fn jsonb_record_validation_edit_equality_and_nulls() -> Result<(), BuildError> {
    let raw = |s: &str| Some(s.as_bytes().to_vec());
    let row = Reading::from_row(&[raw("7"), raw(r#"{"b":false,"a":2.000}"#), None]).unwrap();
    assert!(row.extra.is_none());
    let same = Reading::body()?.cast(br#"{"a":2e0,"b":false}"#).unwrap();
    let edit = row.edit(Reading::id()?)?.set(Reading::body()?, &same)?;
    assert!(edit.into_update().is_none());
    let extra = Reading::extra()?;
    let changed = row
        .edit(Reading::id()?)?
        .set(extra, &Jsonb::null())?
        .into_update()
        .unwrap();
    assert_eq!(changed.statement()?.bindings()[0], Some(b"null".to_vec()));
    let loaded = Reading::from_row(&[raw("7"), raw("{}"), raw("null")]).unwrap();
    assert_eq!(loaded.extra, Some(Jsonb::null()));
    assert!(loaded
        .edit(Reading::id()?)?
        .set_null(extra)?
        .into_update()
        .is_some());
    assert!(Reading::body()?.cast(b"[]").is_err());
    assert!(Reading::insert()?
        .set(Reading::body()?, &Jsonb::null())
        .is_err());
    for (col, record) in [
        (1, [raw("7"), raw("[]"), None]),
        (2, [raw("7"), raw("{}"), raw("invalid")]),
    ] {
        assert_eq!(
            Reading::from_row(&record).err(),
            Some(RowError::Invalid {
                column: col,
                code: FieldCode::InvalidValue
            })
        );
    }
    let docs = PgArray::new(vec![None, Some(Jsonb::null()), Some(same)]).unwrap();
    assert_eq!(
        PgArray::<Jsonb>::decode_bytes(&docs.to_bind_bytes()),
        Ok(docs)
    );
    Ok(())
}

#[test]
fn jsonb_predicates_bind_keys_paths_and_values_in_order() -> Result<(), BuildError> {
    let key = "owner's $1, \"name\"";
    let c = Reading::extra()?;
    let doc = Jsonb::object([(key, Jsonb::integer(4))]).unwrap();
    let mut query = Reading::select(PageLimit::new(1).unwrap())?;
    query.filter(
        c.has_key(key)
            .unwrap()
            .or(c.path_eq(&["a,b", "0", "NULL"], &Jsonb::null()).unwrap())?,
    )?;
    query.filter(c.has_any_key(&["a", "b"]).unwrap())?;
    query.filter(c.has_all_keys(&[""]).unwrap())?;
    query.filter(c.contains(&doc).and(c.contained_by(&doc))?)?;
    let sql = query.sql();
    assert!(
        sql.contains(r#"("metadata" ? $1 OR "metadata" #> $2::text[] = $3::jsonb)"#),
        "{sql}"
    );
    assert!(sql.contains(r#""metadata" ?| $4 AND "metadata" ?& $5"#));
    assert!(sql.contains(r#"("metadata" @> $6 AND "metadata" <@ $7)"#));
    assert!(!sql.contains("owner"));
    assert_eq!(
        query.bind_values(),
        [
            key.as_bytes().to_vec(),
            br#"{"a,b",0,"NULL"}"#.to_vec(),
            b"null".to_vec(),
            b"{a,b}".to_vec(),
            br#"{""}"#.to_vec(),
            doc.to_bind_bytes(),
            doc.to_bind_bytes(),
            b"1".to_vec()
        ]
    );
    assert!(c.has_key("a\0b").is_err());
    assert!(c.has_key(&"x".repeat(8193)).is_err());
    assert!(c.has_any_key(&["x\0"]).is_err());
    assert!(c.path_eq(&["x"; 4096], &doc).is_err());
    Ok(())
}
