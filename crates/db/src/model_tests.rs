use super::{model, BuildError, FieldCode, Id, Model, PageLimit, RowError, Text};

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
