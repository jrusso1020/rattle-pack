use super::{
    model, validate, BuildError, FieldCode, FieldError, Id, Model, PageLimit, RowError, Text,
};

// A consumer's own Result type must not affect generated methods.
type Result<T> = std::result::Result<T, BuildError>;

fn valid_class(value: &Text) -> bool {
    matches!(value.as_bytes(), b"a" | b"b")
}

model! {
    #[derive(Debug, PartialEq, Eq)]
    struct Item("inventory", "items") {
        index: Id => "item_id",
        balance: i64,
        ready: bool,
        label: Option<Text>(1, valid_class) => "class",
    }
}

#[test]
fn names_types_and_projection_order_agree() -> Result<()> {
    let mut query = Item::select(PageLimit::new(4).unwrap())?;
    query
        .eq(&Item::index()?, &Id::new(8).unwrap())?
        .gt(&Item::balance()?, &-10)?
        .eq(&Item::ready()?, &true)?
        .eq(&Item::label()?, &Text::parse(b"a", 1).unwrap())?;
    assert_eq!(
        query.sql(),
        r#"SELECT "item_id", "balance", "ready", "class" FROM "inventory"."items" WHERE "item_id" = $1 AND "balance" > $2 AND "ready" = $3 AND "class" = $4 LIMIT $5"#
    );
    let rows = query
        .fetch(|_, bindings, limit| {
            assert_eq!(limit, 4);
            assert_eq!(bindings, [b"8".as_slice(), b"-10", b"true", b"a", b"4"]);
            Ok::<_, ()>(vec![vec![
                Some(b"8".to_vec()),
                Some(b"-2".to_vec()),
                Some(b"t".to_vec()),
                Some(b"a".to_vec()),
            ]])
        })
        .unwrap();
    assert_eq!(rows[0].index.get(), 8);
    assert_eq!(rows[0].balance, -2);
    assert!(rows[0].ready);
    assert_eq!(rows[0].label.as_ref().unwrap().as_bytes(), b"a");
    Ok(())
}

#[test]
fn nulls_and_malformed_fields_remain_distinct() {
    let mut fields = [
        Some(b"1".to_vec()),
        Some(b"0".to_vec()),
        Some(b"f".to_vec()),
        None,
    ];
    assert_eq!(Item::from_row(&fields).unwrap().label, None);
    assert_eq!(
        Item::from_row(&fields[..3]),
        Err(RowError::FieldCount {
            expected: 4,
            actual: 3
        })
    );
    for (value, code) in [
        ("", FieldCode::Required),
        ("ab", FieldCode::TooLong),
        ("c", FieldCode::InvalidValue),
    ] {
        fields[3] = Some(value.as_bytes().to_vec());
        assert_eq!(
            Item::from_row(&fields),
            Err(RowError::Invalid { column: 3, code })
        );
    }
    fields[2] = None;
    assert_eq!(Item::from_row(&fields), Err(RowError::Null { column: 2 }));
    fields[0] = Some(b"01".to_vec());
    assert_eq!(
        Item::from_row(&fields),
        Err(RowError::Invalid {
            column: 0,
            code: FieldCode::InvalidId
        })
    );
}

#[test]
fn bad_identifiers_and_duplicate_sources_cannot_form_queries() {
    model! { struct Duplicate("items") { id: Id, other: Id => "id" } }
    model! { struct Invalid("items") { id: Id => "item.id" } }
    assert_eq!(Duplicate::table().err(), Some(BuildError::DuplicateColumn));
    assert_eq!(Invalid::table().err(), Some(BuildError::InvalidIdentifier));
    assert_eq!(Invalid::id().err(), Some(BuildError::InvalidIdentifier));
}

#[test]
fn field_names_do_not_shadow_predicates() {
    model! {
        struct Flag("flags") {
            valid_class: bool,
            label: Text(1, valid_class),
        }
    }
    let flag = Flag::from_row(&[Some(b"t".to_vec()), Some(b"a".to_vec())]).unwrap();
    assert!(flag.valid_class);
    assert_eq!(flag.label.as_bytes(), b"a");
}

#[test]
fn required_inputs_use_model_names_and_validate_before_construction() {
    use super::{cast, Params};
    let input = [("ready", "true"), ("balance", "-3"), ("label", "b")];
    let got = cast!(Item { balance, ready, label }, &input => (balance, ready, label));
    assert_eq!(got.unwrap(), (-3, true, Text::parse(b"b", 1).unwrap()));
    let bad = [("ready", "TRUE"), ("label", "c")];
    let mut ran = false;
    let got = cast!(Item { balance, ready, label }, &bad => {
        ran = true;
        (balance,ready,label)
    });
    assert!(!ran);
    assert_eq!(
        got.unwrap_err(),
        [
            FieldError {
                field: "balance",
                code: FieldCode::Required
            },
            FieldError {
                field: "ready",
                code: FieldCode::InvalidValue
            },
            FieldError {
                field: "label",
                code: FieldCode::InvalidValue
            },
        ]
    );
    for name in ["class", "item_id", "index", "unknown input"] {
        let err = cast!(Item { label }, &[(name, "private")] => label).unwrap_err();
        assert_eq!(
            err,
            [FieldError {
                field: "form",
                code: FieldCode::InvalidValue
            }]
        );
    }
    let duplicate = [("label", "a"), ("label", "b")];
    assert_eq!(
        cast!(Item { label }, &duplicate => label).unwrap_err(),
        [FieldError {
            field: "label",
            code: FieldCode::InvalidValue
        }]
    );
    let missing = Params::new(&input[..2], &["balance", "ready", "label"]).unwrap();
    assert_eq!(missing.optional(Item::label().unwrap()), Ok(None));
    assert_eq!(
        Item::label().unwrap().cast(b"ab").unwrap_err().code,
        FieldCode::TooLong
    );
    assert_eq!(
        Item::index().unwrap().cast(b"01").unwrap_err().code,
        FieldCode::InvalidId
    );
}

model! {
    #[derive(Debug, PartialEq, Eq)]
    struct Rating("ratings") {
        id: Id,
        #[validate(validate::range(-2..=2))]
        score: i64 => "points",
        #[validate(validate::format("lowercase", |s| s.iter().all(u8::is_ascii_lowercase)))]
        #[validate(validate::inclusion(&["new", "used"]))]
        state: Option<Text>(4) => "condition",
    }
}

#[test]
fn rules_report_static_metadata_in_declaration_order() -> Result<()> {
    use super::cast;
    let pairs = [("state", "X123"), ("score", "9999")];
    let errors = cast!(Rating { score, state }, &pairs => (score, state)).unwrap_err();
    assert_eq!(
        errors,
        [
            FieldError {
                field: "score",
                code: FieldCode::OutOfRange { min: -2, max: 2 }
            },
            FieldError {
                field: "state",
                code: FieldCode::InvalidFormat { rule: "lowercase" }
            },
        ]
    );
    assert_eq!(errors[0].code.key(), "out_of_range");
    assert_eq!(errors[1].code.key(), "invalid_format");
    assert!(!format!("{errors:?}").contains("X123"));
    let state = Rating::state()?;
    assert_eq!(state.cast(b"new").unwrap().as_bytes(), b"new");
    assert_eq!(state.cast(b"old").unwrap_err().code.key(), "not_included");
    assert_eq!(state.cast(b"LONGER").unwrap_err().code, FieldCode::TooLong);
    assert_eq!(state.cast(b" ").unwrap_err().code, FieldCode::Blank);
    Ok(())
}

#[test]
fn typed_rules_apply_to_assignments_and_returning_but_skip_null() -> Result<()> {
    let mut fields = [Some(b"1".to_vec()), Some(b"2".to_vec()), None];
    let rating = Rating::from_row(&fields).unwrap();
    assert_eq!(rating.state, None);
    let range = FieldCode::OutOfRange { min: -2, max: 2 };
    for score in [-2i64, 0, 2] {
        assert_eq!(
            Rating::score()?.cast(score.to_string().as_bytes()),
            Ok(score)
        );
        Rating::insert()?
            .set(Rating::score()?, &score)?
            .set_null(Rating::state()?)?
            .statement()?;
    }
    for score in [i64::MIN, -3, 3, i64::MAX] {
        fields[1] = Some(score.to_string().into_bytes());
        assert_eq!(
            Rating::from_row(&fields),
            Err(RowError::Invalid {
                column: 1,
                code: range
            })
        );
        let invalid = BuildError::InvalidValue {
            column: "points",
            code: range,
        };
        assert_eq!(
            Rating::insert()?.set(Rating::score()?, &score).err(),
            Some(invalid)
        );
        assert_eq!(
            Rating::update(Rating::id()?, &rating.id)?
                .set(Rating::score()?, &score)
                .err(),
            Some(invalid)
        );
    }
    fields[1] = Some(b"0".to_vec());
    for (text, code) in [
        ("Old", FieldCode::InvalidFormat { rule: "lowercase" }),
        ("old", FieldCode::NotIncluded),
        ("unused", FieldCode::TooLong),
    ] {
        fields[2] = Some(text.as_bytes().to_vec());
        assert_eq!(
            Rating::from_row(&fields),
            Err(RowError::Invalid { column: 2, code })
        );
        let value = Text::parse(text.as_bytes(), 20).unwrap();
        assert_eq!(
            rating
                .edit(Rating::id()?)?
                .set(Rating::state()?, &value)
                .err(),
            Some(BuildError::InvalidValue {
                column: "condition",
                code
            })
        );
    }
    Ok(())
}

#[test]
fn invalid_configuration_never_permits_a_value() {
    let value = Text::parse(b"ok", 2).unwrap();
    assert_eq!(
        validate::inclusion(&[])(&value),
        Err(FieldCode::NotIncluded)
    );
    let bounds = std::ops::RangeInclusive::new(2, 1);
    assert_eq!(
        validate::range(bounds)(&1),
        Err(FieldCode::OutOfRange { min: 2, max: 1 })
    );
}

#[test]
fn optional_input_distinguishes_omission_from_an_invalid_value() -> Result<()> {
    use super::Params;
    fn nonzero(value: &i64) -> std::result::Result<(), FieldCode> {
        if *value == 0 {
            Err(FieldCode::InvalidValue)
        } else {
            Ok(())
        }
    }

    model! {
        struct Ledger("ledger") {
            #[validate(validate::range(-10..=10))]
            #[validate(nonzero)]
            adjustment: Option<i64>,
        }
    }
    let allowed = &["adjustment"];
    let missing: [(&str, &str); 0] = [];
    let absent = Params::new(&missing, allowed).unwrap();
    assert_eq!(absent.optional(Ledger::adjustment()?), Ok(None));
    assert_eq!(Ledger::from_row(&[None]).unwrap().adjustment, None);
    for (raw, result) in [
        ("-1", Ok(Some(-1))),
        ("0", Err(FieldCode::InvalidValue)),
        ("11", Err(FieldCode::OutOfRange { min: -10, max: 10 })),
    ] {
        let input = [("adjustment", raw)];
        let params = Params::new(&input, allowed).unwrap();
        assert_eq!(
            params.optional(Ledger::adjustment()?).map_err(|e| e.code),
            result
        );
    }
    Ok(())
}
