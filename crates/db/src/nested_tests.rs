use super::*;

model! {
    #[derive(Debug)]
    struct List("lists") { id: Id, name: Text(20) }
}

model! {
    #[derive(Debug)]
    struct Task("tasks") {
        key: Id => "task_id",
        list: Option<Id> => "list_id",
        title: Text(8),
    }
}

associations! { has_many List::tasks(id) => Task::owner(list?); }

fn id(n: i64) -> Id {
    Id::new(n).unwrap()
}
fn title(fields: &[(&[u8], &[u8])]) -> Changeset<Text> {
    cast!(Task { title }, fields => title)
}
fn loaded() -> WithChildren<List, Task> {
    WithChildren {
        record: List {
            id: id(1),
            name: Text::parse(b"old", 20).unwrap(),
        },
        children: vec![Task {
            key: id(7),
            list: Some(id(1)),
            title: Text::parse(b"first", 8).unwrap(),
        }],
    }
}
fn nested(limit: u16) -> Nested<List, Task, Option<Id>> {
    List::tasks()
        .unwrap()
        .nested(Task::key().unwrap(), PageLimit::new(limit).unwrap())
        .unwrap()
}
fn child(index: usize, field: &'static str, code: FieldCode) -> NestedError {
    NestedError::Child {
        index,
        error: FieldError { field, code },
    }
}

#[test]
fn casts_parent_and_children_in_order_even_when_the_first_row_fails() {
    let rows = [
        vec![("key", "7"), ("title", "excessive")],
        vec![("key", "7"), ("title", "")],
        vec![("key", "8"), ("title", "ok")],
        vec![("key", "02"), ("title", "ok")],
        vec![],
    ];
    let parent = cast!(List { name }, &[("name", "")] => name);
    let errors = nested(5)
        .cast(Some(&loaded()), parent, &rows, title)
        .err()
        .unwrap();
    assert_eq!(
        errors,
        [
            NestedError::Parent(FieldError {
                field: "name",
                code: FieldCode::Required
            }),
            child(0, "title", FieldCode::TooLong),
            child(1, "key", FieldCode::Conflict),
            child(1, "title", FieldCode::Required),
            child(2, "key", FieldCode::InvalidId),
            child(3, "key", FieldCode::InvalidId),
            child(4, "title", FieldCode::Required),
        ]
    );
}

#[test]
fn no_identity_or_owner_injection_and_no_fallback_to_insert() {
    for pairs in [
        vec![("key", "")],
        vec![("key", "7")],
        vec![("key", "7"), ("key", "7")],
        vec![("task_id", "7")],
        vec![("list", "1")],
        vec![("list_id", "1")],
        vec![("title", "again")],
        vec![("extra", "input")],
    ] {
        let mut row = pairs;
        row.push(("title", "ok"));
        assert!(nested(1).cast(None, Ok(()), &[row], title).is_err());
    }
    let repeated = [[("key", "7"), ("key", "7"), ("title", "ok")]];
    assert!(nested(1)
        .cast(Some(&loaded()), Ok(()), &repeated, title)
        .is_err());
}

#[test]
fn rejects_wrong_or_ambiguous_preloaded_owners_before_casting() {
    let rows = [[("title", "new")]];
    for owner in [None, Some(id(2)), Some(id(1))] {
        let mut snapshot = loaded();
        if owner == Some(id(1)) {
            snapshot.children.push(loaded().children.pop().unwrap());
        } else {
            snapshot.children[0].list = owner;
        }
        let errors = nested(1)
            .cast(Some(&snapshot), Ok(()), &rows, |_| -> Changeset<()> {
                panic!()
            })
            .err()
            .unwrap();
        assert!(matches!(
            errors.as_slice(),
            [NestedError::InvalidSnapshot { .. }]
        ));
    }
}

#[test]
fn rejects_oversize_before_callbacks_and_accepts_empty_or_full_input() {
    let rows = [[("title", "ok")]; 65];
    let errors = nested(64)
        .cast(None, Ok(()), &rows, |_| -> Changeset<()> { panic!() })
        .err()
        .unwrap();
    assert_eq!(errors, [NestedError::TooMany { limit: 64 }]);
    for count in [0, 64] {
        let changes = nested(64)
            .cast(None, Ok(()), &rows[..count], title)
            .unwrap();
        assert_eq!(changes.len(), count);
        assert_eq!(changes.is_empty(), count == 0);
    }
    assert!(nested(1)
        .cast(None, Ok(()), &rows[..1], |_| -> Changeset<()> {
            Err(vec![])
        })
        .is_err());
    assert!(nested(1)
        .cast(None, Err::<(), _>(vec![]), &rows[..1], title)
        .is_err());
}

#[derive(Default)]
struct Tx {
    writes: Vec<(String, Vec<Option<Vec<u8>>>)>,
    results: std::collections::VecDeque<RawRows>,
}
impl Session for Tx {
    type Error = ();
    fn query(&mut self, _: &'static str, _: &[&[u8]], _: usize) -> Result<RawRows, ()> {
        panic!()
    }
    fn select(&mut self, _: &str, _: &[&[u8]], _: usize) -> Result<RawRows, ()> {
        panic!()
    }
    fn dialect(&self) -> Dialect {
        Dialect::Postgres
    }
    fn commit(self) -> Result<(), ()> {
        panic!()
    }
    fn rollback(self) -> Result<(), ()> {
        panic!()
    }
}
impl WriteSession for Tx {
    fn execute_write(&mut self, statement: &WriteStatement) -> Result<RawRows, ()> {
        self.writes
            .push((statement.sql().to_owned(), statement.bindings().to_vec()));
        Ok(self.results.pop_front().expect("unexpected write"))
    }
}
fn row(fields: &[&str]) -> RawRows {
    vec![fields.iter().map(|f| Some(f.as_bytes().to_vec())).collect()]
}
fn changes() -> NestedChangeset<List, Task, Text, Text, Option<Id>> {
    let rows = [
        vec![("title", "insert")],
        vec![("key", "7"), ("title", "edit")],
    ];
    let name = cast!(List { name }, &[("name", "new")] => name);
    nested(2).cast(Some(&loaded()), name, &rows, title).unwrap()
}
fn rename(write: NestedWrite<List>, name: Text) -> Result<NestedWrite<List>, BuildError> {
    write.set(List::name()?, &name)
}
fn retitle(write: NestedWrite<Task>, value: Text) -> Result<NestedWrite<Task>, BuildError> {
    write.set(Task::title()?, &value)
}

#[test]
fn mixed_changes_keep_input_order_and_repeat_owner_predicate() {
    let mut tx = Tx::default();
    tx.results.extend([
        row(&["1", "new"]),
        row(&["9", "1", "insert"]),
        row(&["7", "1", "edit"]),
    ]);
    let draft = changes();
    assert_eq!(draft.parent().as_bytes(), b"new");
    assert_eq!(draft.children()[0].id(), None);
    assert_eq!(draft.children()[1].id(), Some(id(7)));
    let result = draft.apply(&mut tx, rename, retitle).unwrap();
    assert_eq!(result.record.id, id(1));
    assert_eq!(result.children[0].key, id(9));
    assert_eq!(result.children[1].key, id(7));
    assert!(tx.writes[0].0.contains(r#"WHERE "id" = $2"#));
    assert!(tx.writes[1].0.contains(r#"("list_id", "title")"#));
    assert!(tx.writes[2]
        .0
        .contains(r#"WHERE "task_id" = $2 AND "list_id" = $3"#));
    assert_eq!(tx.writes[2].1, row(&["edit", "7", "1"])[0]);
}

#[test]
fn returning_must_match_parent_and_child_scope_and_identity() {
    for bad in [vec![], row(&["2", "wrong"])] {
        let mut tx = Tx::default();
        tx.results.push_back(bad);
        assert_eq!(
            changes().apply(&mut tx, rename, retitle).unwrap_err(),
            NestedWriteError::ParentMismatch
        );
        assert_eq!(tx.writes.len(), 1);
    }
    for bad in [vec![], row(&["7", "2", "edit"]), row(&["8", "1", "edit"])] {
        let mut tx = Tx::default();
        tx.results
            .extend([row(&["1", "new"]), row(&["9", "1", "insert"]), bad]);
        assert_eq!(
            changes().apply(&mut tx, rename, retitle).unwrap_err(),
            NestedWriteError::ChildMismatch { index: 1 }
        );
    }
}

#[test]
fn protected_keys_fail_even_in_trusted_assignment_code() {
    let mut tx = Tx::default();
    let failure = changes().apply(&mut tx, |w, _| w.set(List::id()?, &id(2)), retitle);
    assert_eq!(
        failure.unwrap_err(),
        NestedWriteError::Parent(WriteError::Build(BuildError::ProtectedColumn))
    );
    for column in [Task::key().unwrap(), Task::list().unwrap()] {
        tx.results.push_back(row(&["1", "new"]));
        let failure = changes().apply(&mut tx, rename, |w, _| w.set(column, &id(2)));
        assert_eq!(
            failure.unwrap_err(),
            NestedWriteError::Child {
                index: 0,
                error: WriteError::Build(BuildError::ProtectedColumn)
            }
        );
    }
}

#[test]
fn identity_must_be_a_distinct_non_null_declared_child_column_with_a_reader() {
    let page = PageLimit::new(1).unwrap();
    for (column, error) in [
        (Task::list().unwrap(), BuildError::ProtectedColumn),
        (Task::key().unwrap().nullable(), BuildError::NullKey),
        (Column::new("other").unwrap(), BuildError::UnknownColumn),
        (Column::new("task_id").unwrap(), BuildError::MissingReader),
    ] {
        assert_eq!(
            List::tasks().unwrap().nested(column, page).err(),
            Some(error)
        );
    }
}

#[test]
fn invalid_later_child_blocks_an_otherwise_valid_parent_and_first_child() {
    let mut tx = Tx::default();
    let rows = [
        vec![("title", "first")],
        vec![("key", "8"), ("title", "secret $1")],
    ];
    let parent = cast!(List { name }, &[("name", "changed")] => name);
    let result = nested(2)
        .cast(Some(&loaded()), parent, &rows, title)
        .map(|draft| draft.apply(&mut tx, rename, retitle));
    assert_eq!(
        result.unwrap_err(),
        [
            child(1, "key", FieldCode::InvalidId),
            child(1, "title", FieldCode::TooLong),
        ]
    );
    assert!(tx.writes.is_empty());
}

#[test]
fn a_failed_insert_stops_later_writes_and_preserves_the_input_index() {
    let mut tx = Tx::default();
    tx.results.extend([
        row(&["5", "new"]),
        row(&["9", "5", "insert"]),
        row(&["10", "5", "too long!"]),
    ]);
    let rows = [[("title", "insert")]; 3];
    let changes = nested(3)
        .cast(None, Ok(Text::parse(b"new", 20).unwrap()), &rows, title)
        .unwrap();
    let failed = changes.apply(&mut tx, rename, |w, field| {
        assert!(w.is_insert());
        retitle(w, field)
    });
    assert!(matches!(
        failed,
        Err(NestedWriteError::Child {
            index: 1,
            error: WriteError::Decode(_)
        })
    ));
    assert_eq!(tx.writes.len(), 3);
    assert_eq!(tx.writes[1].1, row(&["5", "insert"])[0]);
}

#[test]
fn empty_collection_is_a_parent_only_edit() {
    let mut tx = Tx::default();
    tx.results.push_back(row(&["1", "new"]));
    let rows: [Vec<(String, String)>; 0] = [];
    let parent = cast!(List { name }, &[("name", "new")] => name);
    let draft = nested(1)
        .cast(Some(&loaded()), parent, &rows, title)
        .unwrap();
    let saved = draft.apply(&mut tx, rename, retitle).unwrap();
    assert_eq!(saved.record.name.as_bytes(), b"new");
    assert!(saved.children.is_empty());
    assert_eq!(tx.writes.len(), 1);
}

#[test]
fn oversized_child_is_rejected_before_copying_fields_and_later_errors_survive() {
    let rows = [vec![("title", "x"); 65], vec![("title", "")]];
    let mut calls = 0;
    let errors = nested(2)
        .cast(None, Ok(()), &rows, |pairs| {
            calls += 1;
            title(pairs)
        })
        .err()
        .unwrap();
    assert_eq!(calls, 1);
    assert_eq!(
        errors,
        [
            child(0, "form", FieldCode::TooLong),
            child(1, "title", FieldCode::Required)
        ]
    );
}

#[test]
fn snapshot_size_is_independent_of_the_submission_limit() {
    let mut current = loaded();
    current.children = (1..=64)
        .map(|n| Task {
            key: id(n),
            list: Some(current.record.id),
            title: Text::parse(b"track", 8).unwrap(),
        })
        .collect();
    let row = [[("key", "64"), ("title", "change")]];
    let edit = nested(1).cast(Some(&current), Ok(()), &row, title).unwrap();
    assert_eq!(edit.children()[0].id(), Some(id(64)));
    current.children.push(Task {
        key: id(65),
        list: Some(current.record.id),
        title: Text::parse(b"track", 8).unwrap(),
    });
    let errors = nested(1)
        .cast(Some(&current), Ok(()), &row, title)
        .err()
        .unwrap();
    assert_eq!(errors, [NestedError::InvalidSnapshot { index: 64 }]);
}

#[test]
fn update_cannot_clear_a_nullable_owner_or_reassign_the_child_key() {
    for clear in [true, false] {
        let mut tx = Tx::default();
        tx.results
            .extend([row(&["1", "new"]), row(&["9", "1", "insert"])]);
        let error = changes()
            .apply(&mut tx, rename, |write, title| {
                if write.is_insert() {
                    retitle(write, title)
                } else if clear {
                    write.set_null(Task::list()?)
                } else {
                    write.set(Task::key()?, &id(2))
                }
            })
            .unwrap_err();
        assert_eq!(
            error,
            NestedWriteError::Child {
                index: 1,
                error: WriteError::Build(BuildError::ProtectedColumn)
            }
        );
        assert_eq!(tx.writes.len(), 2);
    }
}

fn two_tasks() -> WithChildren<List, Task> {
    let mut current = loaded();
    current.children.push(Task {
        key: id(8),
        list: Some(id(1)),
        title: Text::parse(b"second", 8).unwrap(),
    });
    current
}

#[test]
fn removal_is_explicit_independent_and_never_a_field_assignment() {
    for delete in [false, true] {
        for unlink in [false, true] {
            for action in ["delete", "unlink", "", "true", "DELETE", "unknown"] {
                let mut scope = nested(1);
                if delete {
                    scope = scope.allow_delete();
                }
                if unlink {
                    scope = scope.allow_unlink();
                }
                let changes = scope.cast(
                    Some(&loaded()),
                    Ok(()),
                    &[[("_remove", action), ("key", "7")]],
                    |_| -> Changeset<()> { panic!("removal reached field callback") },
                );
                match action {
                    "delete" if delete => {
                        assert_eq!(changes.unwrap().children(), &[ChildChange::Delete(id(7))])
                    }
                    "unlink" if unlink => {
                        assert_eq!(changes.unwrap().children(), &[ChildChange::Unlink(id(7))])
                    }
                    _ => assert_eq!(
                        changes.err().unwrap(),
                        [child(0, "_remove", FieldCode::InvalidValue)]
                    ),
                }
            }
        }
    }
}

#[test]
fn removal_requires_one_loaded_identity_and_no_other_fields() {
    let remove = ("_remove", "delete");
    for row in [
        vec![remove],
        vec![("key", ""), remove],
        vec![("key", "07"), remove],
        vec![("key", "8"), remove],
        vec![("task_id", "7"), remove],
        vec![("key", "7"), remove, remove],
        vec![("key", "7"), remove, ("_remove", "unlink")],
        vec![("key", "7"), remove, ("title", "x")],
        vec![("key", "7"), remove, ("list_id", "1")],
        vec![("key", "7"), ("key", "7"), remove],
    ] {
        let result = nested(1).allow_delete().allow_unlink().cast(
            Some(&loaded()),
            Ok(()),
            &[row],
            |_| -> Changeset<()> { panic!("invalid removal reached field callback") },
        );
        assert!(result.is_err());
    }
    let rows = [[("key", "7"), remove]];
    assert_eq!(
        nested(1)
            .allow_delete()
            .cast(None, Ok(()), &rows, title)
            .err()
            .unwrap(),
        [child(0, "key", FieldCode::InvalidId)]
    );
    assert_eq!(
        nested(1)
            .allow_delete()
            .cast(Some(&loaded()), Ok(()), &[vec![remove]], title)
            .err()
            .unwrap(),
        [child(0, "key", FieldCode::Required)]
    );
}

#[test]
fn edits_and_removals_share_limits_and_identity_checks() {
    let scope = || nested(3).allow_unlink().allow_delete();
    let actions = [
        ("title", "next"),
        ("_remove", "delete"),
        ("_remove", "unlink"),
    ];
    for a in actions {
        for b in actions {
            let rows = [[("key", "7"), a], [("key", "7"), b]];
            assert_eq!(
                scope()
                    .cast(Some(&loaded()), Ok(()), &rows, title)
                    .err()
                    .unwrap(),
                [child(1, "key", FieldCode::Conflict)]
            );
            assert_eq!(
                nested(1)
                    .allow_unlink()
                    .allow_delete()
                    .cast(Some(&loaded()), Ok(()), &rows, title)
                    .err()
                    .unwrap(),
                [NestedError::TooMany { limit: 1 }]
            );
        }
    }
    let rows = [
        vec![("key", "7"), ("_remove", "unlink")],
        vec![],
        vec![("key", "8"), ("_remove", "delete")],
    ];
    assert_eq!(
        scope()
            .cast(Some(&loaded()), Ok(()), &rows, title)
            .err()
            .unwrap(),
        [
            child(1, "title", FieldCode::Required),
            child(2, "key", FieldCode::InvalidId)
        ]
    );
}

fn removal(action: &str) -> NestedChangeset<List, Task, Text, Text, Option<Id>> {
    let rows = [[("key", "7"), ("_remove", action)]];
    let parent = cast!(List { name }, &[("name", "new")] => name);
    nested(1)
        .allow_delete()
        .allow_unlink()
        .cast(Some(&loaded()), parent, &rows, title)
        .unwrap()
}

#[test]
fn removal_checks_returned_identity_and_owner_and_requires_one_match() {
    for action in ["delete", "unlink"] {
        for response in [
            vec![],
            row(&["7", "2", "other"]),
            row(&["9", "1", "first"]),
            row(&["7", "1", "first"]),
            vec![vec![Some(b"7".to_vec()), None, Some(b"first".to_vec())]],
            vec![vec![Some(b"9".to_vec()), None, Some(b"first".to_vec())]],
        ] {
            let mut tx = Tx::default();
            let valid = if action == "delete" {
                response == row(&["7", "1", "first"])
            } else {
                response == vec![vec![Some(b"7".to_vec()), None, Some(b"first".to_vec())]]
            };
            tx.results.extend([row(&["1", "new"]), response]);
            let saved =
                removal(action).apply(&mut tx, rename, |_, _| panic!("assignment during removal"));
            if valid {
                assert!(saved.unwrap().children.is_empty());
            } else {
                assert_eq!(
                    saved.unwrap_err(),
                    NestedWriteError::ChildMismatch { index: 0 }
                );
            }
        }
    }
}

#[test]
fn binding_and_input_positions_survive_interleaved_removals() {
    let rows = [
        vec![("key", "8"), ("_remove", "unlink")],
        vec![("title", "insert")],
        vec![("_remove", "delete"), ("key", "7")],
        vec![("title", "later")],
    ];
    for stale in [true, false] {
        let parent = cast!(List { name }, &[("name", "new")] => name);
        let draft = nested(4)
            .allow_delete()
            .allow_unlink()
            .cast(Some(&two_tasks()), parent, &rows, title)
            .unwrap();
        assert_eq!(draft.len(), 4);
        let mut tx = Tx::default();
        tx.results.extend([
            row(&["1", "new"]),
            vec![vec![Some(b"8".to_vec()), None, Some(b"second".to_vec())]],
            row(&["9", "1", "insert"]),
            if stale {
                vec![]
            } else {
                row(&["7", "1", "first"])
            },
            row(&["10", "1", "later"]),
        ]);
        let result = draft.apply(&mut tx, rename, retitle);
        assert!(tx.writes[1]
            .0
            .contains(r#"SET "list_id" = $1 WHERE "task_id" = $2 AND "list_id" = $3"#));
        assert_eq!(
            tx.writes[1].1,
            [None, Some(b"8".to_vec()), Some(b"1".to_vec())]
        );
        assert!(tx.writes[3]
            .0
            .contains(r#"DELETE FROM "public"."tasks" WHERE "task_id" = $1 AND "list_id" = $2"#));
        assert_eq!(tx.writes[3].1, row(&["7", "1"])[0]);
        if stale {
            assert_eq!(
                result.unwrap_err(),
                NestedWriteError::ChildMismatch { index: 2 }
            );
            assert_eq!(tx.writes.len(), 4);
        } else {
            let saved = result.unwrap();
            assert_eq!(
                saved.children.iter().map(|t| t.key).collect::<Vec<_>>(),
                [id(9), id(10)]
            );
        }
    }
}

#[test]
fn ambiguous_or_undecodable_removal_responses_retain_the_child_index() {
    for action in ["delete", "unlink"] {
        let duplicate = vec![row(&["7", "1", "first"]).remove(0); 2];
        for (rows, error) in [
            (duplicate, WriteError::TooManyRows),
            (
                row(&["7", "1"]),
                WriteError::Decode(RowError::FieldCount {
                    expected: 3,
                    actual: 2,
                }),
            ),
        ] {
            let mut tx = Tx::default();
            tx.results.extend([row(&["1", "new"]), rows]);
            assert_eq!(
                removal(action).apply(&mut tx, rename, retitle).unwrap_err(),
                NestedWriteError::Child { index: 0, error }
            );
        }
    }
}

#[test]
fn control_name_collision_and_nonnullable_manual_link_are_rejected() {
    let limit = PageLimit::new(1).unwrap();
    let reserved = Column::mapped("_remove", "task_id")
        .unwrap()
        .read_with(|task: &Task| Some(&task.key));
    assert_eq!(
        List::tasks().unwrap().nested(reserved, limit).err(),
        Some(BuildError::ProtectedColumn)
    );
    let required_column = Column::mapped("list", "list_id").unwrap();
    let relation = HasMany::new(
        |p: &List| p.id,
        |c: &Task| c.list,
        List::id().unwrap(),
        required_column,
    );
    let changes = relation
        .nested(Task::key().unwrap(), limit)
        .unwrap()
        .allow_unlink()
        .cast(
            Some(&loaded()),
            Ok(()),
            &[[("key", "7"), ("_remove", "unlink")]],
            title,
        );
    assert_eq!(
        changes.err().unwrap(),
        [child(0, "_remove", FieldCode::InvalidValue)]
    );
}

model! { struct Item("items") { id: Uuid, list_id: Id, done: bool } }
model! { struct Folder("folders") { id: Uuid, active: bool } }
model! { struct File("files") { id: Id, folder_id: Option<Uuid>, active: bool } }
associations! {
    has_many List::items(id) => Item::list(list_id);
    has_many Folder::files(id: Uuid) => File::folder(folder_id?);
}

#[test]
fn nested_uuid_children_compare_canonical_keys_and_require_a_snapshot_match(
) -> Result<(), BuildError> {
    let key = Uuid::from_bytes([0xab; 16]);
    let text = key.to_string();
    let upper = text.to_uppercase();
    let snapshot = WithChildren {
        record: loaded().record,
        children: vec![Item {
            id: key,
            list_id: id(1),
            done: false,
        }],
    };
    let cast = |rows: &[Vec<(&str, &str)>]| {
        List::items()
            .unwrap()
            .nested(Item::id().unwrap(), PageLimit::new(2).unwrap())
            .unwrap()
            .cast(Some(&snapshot), Ok(()), rows, |_| Ok(true))
    };
    for (raw, code) in [
        ("7", FieldCode::InvalidValue),
        ("00000000-0000-0000-0000-000000000000", FieldCode::InvalidId),
    ] {
        assert_eq!(
            cast(&[vec![("id", raw)]]).err().unwrap(),
            [child(0, "id", code)]
        );
    }
    assert_eq!(
        cast(&[vec![("id", &upper)], vec![("id", &text)]])
            .err()
            .unwrap(),
        [child(1, "id", FieldCode::Conflict)]
    );
    let changes = cast(&[vec![("id", &upper)]]).unwrap();
    assert_eq!(changes.children()[0].id(), Some(key));
    assert!(matches!(
        List::items()?.nested(Item::id()?.nullable(), PageLimit::new(1).unwrap()),
        Err(BuildError::NullKey)
    ));
    Ok(())
}

#[test]
fn nested_uuid_owner_is_bound_and_checked_for_integer_children() -> Result<(), BuildError> {
    let owner = Uuid::from_bytes([0xcd; 16]);
    let text = owner.to_string();
    let mut snapshot = WithChildren {
        record: Folder {
            id: owner,
            active: false,
        },
        children: vec![File {
            id: id(9),
            folder_id: Some(owner),
            active: false,
        }],
    };
    let cast = |loaded: &WithChildren<Folder, File>| {
        Folder::files()
            .unwrap()
            .nested(File::id().unwrap(), PageLimit::new(1).unwrap())
            .unwrap()
            .allow_unlink()
            .cast(Some(loaded), Ok(true), &[[("id", "9")]], |_| Ok(true))
    };
    let mut tx = Tx::default();
    tx.results.extend([
        row(&[&text, "t"]),
        row(&["9", "00000000-0000-0000-0000-000000000000", "t"]),
    ]);
    let result = cast(&snapshot).unwrap().apply(
        &mut tx,
        |write, flag| write.set(Folder::active()?, &flag),
        |write, flag| write.set(File::active()?, &flag),
    );
    assert!(matches!(
        result,
        Err(NestedWriteError::ChildMismatch { index: 0 })
    ));
    assert_eq!(&tx.writes[1].1[1..], &row(&["9", &text])[0]);
    snapshot.children[0].folder_id = None;
    assert!(matches!(
        cast(&snapshot).err().unwrap().as_slice(),
        [NestedError::InvalidSnapshot { index: 0 }]
    ));
    Ok(())
}

mod composite {
    use super::*;

    model! { struct Board("boards") {org:Id, number:Id, title:Text(8)} }
    model! {
        struct Card("cards") {
            id:Id,
            tenant:Id => "org_id",
            board:Option<Id> => "board_number",
            title:Text(8),
        }
    }
    associations! {has_many Board::cards(org,number) => Card::owner(tenant,board?);}

    fn scope() -> CompositeNested<Board, Card, Id, Option<Id>> {
        Board::cards()
            .unwrap()
            .nested(
                (id(1), id(9)),
                Card::id().unwrap(),
                PageLimit::new(3).unwrap(),
            )
            .unwrap()
    }

    fn current() -> WithChildren<Board, Card> {
        WithChildren {
            record: Board {
                org: id(1),
                number: id(9),
                title: Text::parse(b"Board", 8).unwrap(),
            },
            children: vec![Card {
                id: id(7),
                tenant: id(1),
                board: Some(id(9)),
                title: Text::parse(b"Card", 8).unwrap(),
            }],
        }
    }

    #[test]
    fn nested_cast_rejects_cross_tenant_snapshots_and_both_owner_aliases() {
        let mut snapshot = current();
        let rows = [[("id", "7")]];
        snapshot.record.org = id(2);
        let cast = |snapshot: &WithChildren<Board, Card>| {
            scope()
                .cast(Some(snapshot), Ok(()), &rows, |_| Ok(()))
                .err()
        };
        assert_eq!(cast(&snapshot), Some(vec![NestedError::ParentMismatch]));
        snapshot.record.org = id(1);
        snapshot.children[0].tenant = id(2);
        assert_eq!(
            cast(&snapshot),
            Some(vec![NestedError::InvalidSnapshot { index: 0 }])
        );
        for name in ["tenant", "org_id", "board", "board_number"] {
            let draft = scope().cast(None, Ok(()), &[[(name, "1")]], |_| Ok(()));
            assert_eq!(
                draft.err(),
                Some(vec![child(0, "form", FieldCode::InvalidValue)])
            );
        }
    }

    #[test]
    fn all_three_child_keys_are_protected_and_unlink_rechecks_tenant() {
        let snapshot = current();
        let rename =
            |write: NestedWrite<Board>, ()| write.set(Board::title()?, &snapshot.record.title);
        for column in [
            Card::id().unwrap(),
            Card::tenant().unwrap(),
            Card::board().unwrap(),
        ] {
            let draft = scope()
                .cast(Some(&snapshot), Ok(()), &[[("id", "7")]], |_| Ok(()))
                .unwrap();
            let mut tx = Tx::default();
            tx.results.push_back(row(&["1", "9", "Board"]));
            let result = draft.apply(&mut tx, rename, |write, ()| write.set(column, &id(2)));
            assert!(matches!(
                result,
                Err(NestedWriteError::Child {
                    index: 0,
                    error: WriteError::Build(BuildError::ProtectedColumn)
                })
            ));
        }
        let draft = scope()
            .allow_unlink()
            .cast(
                Some(&snapshot),
                Ok(()),
                &[[("id", "7"), ("_remove", "unlink")]],
                |_| Ok(()),
            )
            .unwrap();
        let mut tx = Tx::default();
        let mut changed = row(&["7", "2", "9", "Card"]);
        changed[0][2] = None;
        tx.results.extend([row(&["1", "9", "Board"]), changed]);
        let result = draft.apply(&mut tx, rename, |_, ()| {
            panic!("unlink does not assign fields")
        });
        assert!(matches!(
            result,
            Err(NestedWriteError::ChildMismatch { index: 0 })
        ));
    }
}

mod wide {
    use super::*;

    model! { struct TaskGroup("task_groups") {
        org: Id, site: Id, floor: Id, aisle: Id, rack: Id, shelf: Id, bay: Id, slot: Id, revision: Id
    } }
    model! { struct Tag("tags") {
        id: Id, org: Option<Id>, site: Option<Id>, floor: Option<Id>, aisle: Option<Id>,
        rack: Option<Id>, shelf: Option<Id>, bay: Option<Id>, slot: Option<Id> => "slot_no"
    } }
    associations! {
        has_many TaskGroup::tags(org, site, floor, aisle, rack, shelf, bay, slot)
            => Tag::group(org?, site?, floor?, aisle?, rack?, shelf?, bay?, slot?);
    }

    #[test]
    fn unlink_all_eight_keys_checks_the_child_and_every_owner_field() -> Result<(), BuildError> {
        let owner =
            TaskGroup::from_row(&row(&["1", "2", "3", "4", "5", "6", "7", "8", "1"])[0]).unwrap();
        let tag = Tag::from_row(&row(&["9", "1", "2", "3", "4", "5", "6", "7", "8"])[0]).unwrap();
        let current = WithChildren {
            record: owner,
            children: vec![tag],
        };
        let scope = || {
            TaskGroup::tags()?.nested(
                (id(1), id(2), id(3), id(4), id(5), id(6), id(7), id(8)),
                Tag::id()?,
                PageLimit::new(1).unwrap(),
            )
        };
        for name in ["slot", "slot_no"] {
            let cast = scope()?.cast(Some(&current), Ok(()), &[[(name, "4")]], |_| Ok(()));
            assert_eq!(
                cast.err(),
                Some(vec![child(0, "form", FieldCode::InvalidValue)])
            );
        }
        let draft = scope()?
            .allow_unlink()
            .cast(
                Some(&current),
                Ok(()),
                &[[("id", "9"), ("_remove", "unlink")]],
                |_| Ok(()),
            )
            .unwrap();
        let mut tx = Tx::default();
        let mut detached = vec![None; 9];
        detached[0] = Some(b"9".to_vec());
        tx.results.extend([
            row(&["1", "2", "3", "4", "5", "6", "7", "8", "2"]),
            vec![detached],
        ]);
        let result = draft
            .apply(
                &mut tx,
                |write, ()| write.set(TaskGroup::revision()?, &id(2)),
                |_, ()| panic!(),
            )
            .unwrap();
        assert!(result.children.is_empty());
        let (sql, params) = &tx.writes[1];
        assert_eq!(sql.matches(" = NULL").count(), 8);
        assert!(sql.contains(r#"WHERE "id" = $1"#) && sql.contains(r#""slot_no" = $9"#));
        assert_eq!(
            *params,
            row(&["9", "1", "2", "3", "4", "5", "6", "7", "8"])[0]
        );
        Ok(())
    }
}
