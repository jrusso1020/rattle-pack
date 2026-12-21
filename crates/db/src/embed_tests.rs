use super::*;
use EmbedSegment::{Field, Index};

embed! {
    struct Window {
        #[validate(validate::range(1..=60))]
        minutes: i64,
    }
}

embed! {
    struct Stop {
        room: Id,
        slot: Window => "time",
        confirmed: Option<bool>,
    }
}

embed! {
    struct Plan {
        stops: Vec<Stop>,
        label: String,
    }
}

fn nonempty_label(plan: &Embedded<Plan>) -> Result<(), FieldCode> {
    if plan.value().label.is_empty() {
        return Err(FieldCode::Blank);
    }
    Ok(())
}

model! {
    struct Delivery("deliveries") {
        id: Id,
        #[validate(nonempty_label)]
        plan: Option<Embedded<Plan>>,
    }
    virtuals {
        selected: bool = false,
        warnings: Vec<String> = Vec::new(),
    }
}

#[test]
fn embedded_paths_match_on_input_and_typed_replacement() {
    let json = br#"{"stops":[{"room":1,"time":{"minutes":5}},{"room":2,"time":{"minutes":0}}],"label":"private"}"#;
    let problem = Embedded::<Plan>::parse(json).unwrap_err();
    assert_eq!(
        problem.path,
        [Field("stops"), Index(1), Field("time"), Field("minutes")]
    );
    assert_eq!(problem.code, FieldCode::OutOfRange { min: 1, max: 60 });
    assert!(!format!("{problem:?}").contains("private"));
    let column = Delivery::plan().unwrap();
    assert_eq!(
        column.cast_embed(json).unwrap_err(),
        problem.clone().at(Field("plan"))
    );
    assert_eq!(
        column
            .cast_embed(br#"{"label":"","stops":[]}"#)
            .unwrap_err(),
        EmbedError {
            path: vec![Field("plan")],
            code: FieldCode::Blank
        }
    );
    let stop = |minutes| Stop {
        room: Id::new(1).unwrap(),
        slot: Window { minutes },
        confirmed: None,
    };
    let replacement = Plan {
        stops: vec![stop(3), stop(0)],
        label: String::new(),
    };
    assert_eq!(Embedded::new(replacement).unwrap_err(), problem);
    assert_eq!(
        Delivery::plan().unwrap().cast(json).unwrap_err().code,
        problem.code
    );
    assert_eq!(
        Delivery::from_row(&[Some(vec![b'1']), Some(json.to_vec())]).err(),
        Some(RowError::Invalid {
            column: 1,
            code: problem.code
        })
    );
}

#[test]
fn typed_documents_keep_json_types_missing_keys_and_exact_ids() {
    type Stops = Embedded<Vec<Stop>>;
    let raw = br#"[{"room":9007199254740993,"time":{"minutes":5.0}},{"room":2,"time":{"minutes":1},"confirmed":null}]"#;
    let values = Stops::parse(raw).unwrap();
    assert_eq!(values.value()[0].room.get(), 9007199254740993);
    assert_eq!(values.value()[0].confirmed, None);
    let json = Jsonb::parse(&values.to_bind_bytes()).unwrap();
    let stops = json.as_array().unwrap();
    assert!(stops[0].get("confirmed").is_none());
    assert!(stops[1].get("confirmed").unwrap().is_null());
    assert_eq!(Stops::parse(&values.to_bind_bytes()).unwrap(), values);
    for bad in [
        "null",
        "{}",
        "[null]",
        r#"[{"room":"1","time":{"minutes":5}}]"#,
        r#"[{"room":1,"time":{"minutes":1.2}}]"#,
        r#"[{"room":1,"time":{"minutes":9223372036854775808}}]"#,
        r#"[{"room":1,"time":{"minutes":1},"secret":true}]"#,
        r#"[{"room":1,"time":{"minutes":1},"confirmed":1}]"#,
    ] {
        let error = Stops::parse(bad.as_bytes()).unwrap_err();
        assert!(!format!("{error:?}").contains("secret"));
    }
    assert_eq!(
        Stops::parse(br#"[{"room":1}]"#).unwrap_err().code,
        FieldCode::Required
    );
    assert_eq!(
        Embedded::new(Plan {
            stops: vec![],
            label: "x".repeat(8192)
        })
        .unwrap_err()
        .code,
        FieldCode::TooLong
    );
    embed! { struct Duplicate { one: i64 => "key", two: i64 => "key" } }
    assert!(Embedded::new(Duplicate { one: 1, two: 2 }).is_err());
    assert!(Embedded::<Duplicate>::parse(br#"{"key":1}"#).is_err());
}

#[test]
fn virtual_fields_are_local_and_embedded_changes_compare_storage() -> Result<(), BuildError> {
    let fields = [
        Some(vec![b'1']),
        Some(br#"{"label":"secret","stops":[]}"#.to_vec()),
    ];
    let mut delivery = Delivery::from_row(&fields).unwrap();
    delivery.selected = true;
    delivery.warnings.push("unsaved".into());
    let saved = Delivery::from_row(&fields).unwrap();
    assert!(!saved.selected && saved.warnings.is_empty());
    assert_eq!(Delivery::COLUMNS, ["id", "plan"]);
    let column = Delivery::plan()?;
    let original = saved.plan.unwrap();
    assert!(!format!("{original:?}").contains("secret"));
    let same = Embedded::<Plan>::parse(br#"{"stops":[],"label":"secret"}"#).unwrap();
    assert!(delivery
        .edit(Delivery::id()?)?
        .set(column, &same)?
        .into_update()
        .is_none());
    assert!(delivery
        .edit(Delivery::id()?)?
        .set_null(column)?
        .into_update()
        .is_some());
    assert!(Delivery::from_row(&[Some(vec![b'1']), None])
        .unwrap()
        .plan
        .is_none());
    assert!(Delivery::from_row(&[Some(vec![b'1']), Some(b"null".to_vec())]).is_err());
    Ok(())
}

#[test]
fn embedded_writes_reject_unrepresentable_nulls() {
    // JSON null can represent only one level of absence.
    embed! { struct Patch { signed: Option<Option<bool>> } }
    let ambiguous = Patch { signed: Some(None) };
    assert_eq!(
        Embedded::new(ambiguous).unwrap_err(),
        EmbedError {
            path: vec![Field("signed")],
            code: FieldCode::InvalidValue
        }
    );
}

#[test]
fn recursive_records_observe_the_jsonb_depth_limit_on_construction() {
    embed! { struct Node { children: Vec<Node> } }
    let mut tree = Node { children: vec![] };
    for _ in 1..16 {
        tree = Node {
            children: vec![tree],
        };
    }
    tree.validate_embed().unwrap();
    let too_deep = Node {
        children: vec![tree],
    };
    assert_eq!(
        too_deep.validate_embed().unwrap_err().code,
        FieldCode::TooLong
    );
}

mod list {
    use super::*;
    use EmbedChange::{Insert, Remove, Replace};
    use EmbedListError::{
        AlreadyExists, DuplicateChange, DuplicateStored, InvalidDocument, InvalidItem, UnknownKey,
    };

    embed! {
        struct Entry {
            key: Uuid => "entry_id",
            #[validate(validate::range(1..=9))]
            rank: i64,
            note: Option<String>,
        }
    }
    embed! {
        struct Book {
            #[validate(at_least_one)]
            entries: Vec<Entry> => "line items",
            memo: Option<String>,
        }
    }

    fn at_least_one(items: &[Entry]) -> Result<(), FieldCode> {
        if items.is_empty() {
            Err(FieldCode::Required)
        } else {
            Ok(())
        }
    }
    fn key(n: u8) -> Uuid {
        Uuid::from_bytes([n; 16])
    }
    fn entry(n: u8, rank: i64) -> Entry {
        Entry {
            key: key(n),
            rank,
            note: None,
        }
    }

    #[test]
    fn list_edits_match_original_ids_and_preserve_omitted_json() {
        let input = format!(
            r#"{{"line items":[{{"entry_id":"{}","rank":3}},{{"entry_id":"{}","rank":5}},{{"entry_id":"{}","rank":1}}]}}"#,
            key(3),
            key(5),
            key(1)
        );
        let book = Embedded::<Book>::parse(input.as_bytes()).unwrap();
        let patch = book
            .edit_list(
                Book::entries(),
                Entry::key(),
                [
                    Insert(entry(9, 9)),
                    Remove(key(3)),
                    Replace(entry(1, 2)),
                    Insert(entry(4, 4)),
                ],
            )
            .unwrap();
        assert!(patch.changed());
        let updated = patch.replacement();
        let items = &updated.value().entries;
        assert_eq!(
            items.iter().map(|e| e.key).collect::<Vec<_>>(),
            [key(5), key(1), key(9), key(4)]
        );
        assert_eq!(items[1].rank, 2);
        assert!(updated.document().get("memo").is_none());
        let stored = updated
            .document()
            .get("line items")
            .unwrap()
            .as_array()
            .unwrap();
        assert!(stored[0].get("note").is_none());
        assert_eq!(stored[1].get("note"), Some(&Jsonb::null()));
        assert_eq!(book.value().entries.len(), 3);
        let clear = book.edit_list(
            Book::entries(),
            Entry::key(),
            [Remove(key(1)), Remove(key(5)), Remove(key(3))],
        );
        assert!(
            matches!(clear, Err(InvalidDocument(error)) if error.path == [Field("line items")] && error.code == FieldCode::Required)
        );
    }

    #[test]
    fn root_lists_reject_ambiguous_or_invalid_edits_before_writes() {
        let duplicate = Embedded::new(vec![entry(1, 1), entry(1, 2)]).unwrap();
        assert!(matches!(
            duplicate.edit_items(Entry::key(), []),
            Err(DuplicateStored { index: 1 })
        ));
        let list = Embedded::new(vec![entry(1, 1)]).unwrap();
        let edit = |changes: Vec<EmbedChange<Entry, Uuid>>| list.edit_items(Entry::key(), changes);
        assert!(matches!(
            edit(vec![Remove(key(3))]),
            Err(UnknownKey { index: 0 })
        ));
        assert!(matches!(
            edit(vec![Replace(entry(2, 3))]),
            Err(UnknownKey { index: 0 })
        ));
        assert!(matches!(
            edit(vec![Insert(entry(1, 2))]),
            Err(AlreadyExists { index: 0 })
        ));
        assert!(matches!(
            edit(vec![Remove(key(1)), Insert(entry(1, 2))]),
            Err(DuplicateChange { index: 1 })
        ));
        assert!(
            matches!(edit(vec![Insert(entry(2,2)),Replace(entry(1,0))]), Err(InvalidItem {index:1,error}) if error.path == [Field("rank")])
        );
        assert!(!edit(vec![]).unwrap().changed());
        assert!(!edit(vec![Replace(entry(1, 1))]).unwrap().changed());
        assert!(edit(vec![Remove(key(1))])
            .unwrap()
            .replacement()
            .value()
            .is_empty());
    }

    #[test]
    fn combined_document_budget_includes_untouched_members() {
        let book = Embedded::new(Book {
            entries: vec![entry(1, 1)],
            memo: Some("m".repeat(8050)),
        })
        .unwrap();
        let mut added = entry(2, 2);
        added.note = Some("n".repeat(100));
        let result = book.edit_list(Book::entries(), Entry::key(), [Insert(added)]);
        assert!(matches!(result, Err(InvalidDocument(error)) if error.code == FieldCode::TooLong));
    }

    #[test]
    fn guarded_assignment_preserves_row_scope_and_column_rules() -> Result<(), BuildError> {
        let plan = Embedded::<Plan>::parse(
            br#"{"label":"test","stops":[{"room":7,"time":{"minutes":5}}]}"#,
        )
        .unwrap();
        let id = Id::new(4).unwrap();
        let patch = plan
            .edit_list(Plan::stops(), Stop::room(), [Remove(Id::new(7).unwrap())])
            .unwrap();
        let column = Delivery::plan()?;
        let stmt = Delivery::update(Delivery::id()?, &id)?
            .set_embed(column, &patch)?
            .statement()?;
        assert_eq!(
            stmt.sql(),
            r#"UPDATE "public"."deliveries" SET "plan" = $1 WHERE "id" = $2 AND "plan" = $3 RETURNING "id", "plan""#
        );
        assert_eq!(
            stmt.bindings(),
            [
                Some(patch.replacement().to_bind_bytes()),
                Some(b"4".to_vec()),
                Some(plan.to_bind_bytes())
            ]
        );
        let reject = column.validate_with(|_| Err(FieldCode::Blank));
        assert!(matches!(
            Delivery::update(Delivery::id()?, &id)?.set_embed(reject, &patch),
            Err(BuildError::InvalidValue {
                code: FieldCode::Blank,
                ..
            })
        ));
        Ok(())
    }
}
