use super::{associations, model, BuildError, Column, FieldCode, Id, PageLimit, Text};

model! {
    struct Parent("parents") { key: Id => "parent_key" }
}

fn valid_name(value: &Text) -> bool {
    value.as_bytes() != b"invalid"
}

model! {
    struct Child("records", "children") {
        id: Id,
        parent: Id => "parent_id",
        title: Text(24, valid_name),
        memo: Option<Text>(10),
        version: Id,
    }
}

model! { struct Loan("loans") { id: Id, reader: Option<Id> => "reader_id" } }

associations! {
    has_many Parent::loans(key) => Loan::borrower(reader?);
    has_many Parent::children(key) => Child::owner(parent);
}

#[test]
fn declared_keys_drive_both_scopes() -> Result<(), BuildError> {
    let id = Id::new(7).unwrap();
    let limit = PageLimit::new(5).unwrap();
    let parent = Parent { key: id };
    let children = Parent::children()?
        .preload(&parent, Child::select(limit)?, |sql, params, _| {
            assert!(sql.contains(r#""parent_id" IN ($1)"#));
            assert_eq!(params[0], b"7");
            Ok::<_, ()>(vec![vec![
                Some(b"1".to_vec()),
                Some(b"7".to_vec()),
                Some(b"ok".to_vec()),
                None,
                Some(b"1".to_vec()),
            ]])
        })
        .unwrap();
    let result = Child::owner()?
        .preload_many(&children, Parent::select(limit)?, |sql, params, _| {
            assert!(sql.contains(r#""parent_key" IN ($1)"#));
            assert_eq!(params[0], b"7");
            Ok::<_, ()>(vec![vec![Some(b"7".to_vec())]])
        })
        .unwrap();
    assert_eq!(result.parents[0].key, id);
    assert_eq!(result.child_to_parent, [0]);
    Ok(())
}

#[test]
fn insert_preserves_source_slots_and_omitted_defaults() -> Result<(), BuildError> {
    let value = Text::parse(b"Hi ' $1; --", 24).unwrap();
    let insert = Child::insert()?
        .set(Child::title()?, &value)?
        .set_from(
            Child::parent()?,
            Parent::table()?,
            Parent::key()?,
            &Id::new(9).unwrap(),
        )?
        .set_null(Child::memo()?)?
        .on_conflict_do_nothing(Child::id()?)?
        .statement()?;
    assert_eq!(
        insert.sql(),
        r#"INSERT INTO "records"."children" ("title", "parent_id", "memo") SELECT $1, "parent_key", $3 FROM "public"."parents" WHERE "parent_key" = $2 ON CONFLICT ("id") DO NOTHING RETURNING "id", "parent_id", "title", "memo", "version""#
    );
    assert_eq!(
        insert.bindings(),
        [Some(value.into_bytes()), Some(b"9".to_vec()), None]
    );
    Ok(())
}

model! {
    struct Draft("drafts") {
        id: Id,
        #[lock_version]
        revision: Id => "row_version",
        published: bool,
    }
}

#[test]
fn declared_version_is_managed_on_every_write_path() -> Result<(), BuildError> {
    let id = Id::new(5).unwrap();
    let required = Some(BuildError::VersionRequired {
        column: "row_version",
    });
    let readonly = Some(BuildError::ReadOnly {
        column: "row_version",
    });
    let update = || Draft::update(Draft::id()?, &id)?.set(Draft::published()?, &true);
    assert_eq!(
        Draft::insert()?.set(Draft::revision()?, &id).err(),
        readonly
    );
    assert_eq!(
        update()?
            .set_default(Column::<Draft, Id>::mapped("alias", "row_version")?)
            .err(),
        readonly
    );
    assert_eq!(
        update()?
            .filter(Draft::revision()?, &id)?
            .bulk_statement()
            .err(),
        required
    );
    assert_eq!(
        Draft::delete(Draft::id()?, &id)?.statement().err(),
        required
    );
    assert_eq!(update()?.optimistic_lock(Draft::id()?, id).err(), required);
    let insert = || {
        Draft::insert()?
            .set(Draft::id()?, &id)?
            .set(Draft::published()?, &true)
    };
    let replace = super::Conflict::on(Draft::id()?).replace(Draft::published()?)?;
    assert_eq!(insert()?.on_conflict(replace).err(), required);
    let skip = insert()?
        .on_conflict_do_nothing(Draft::id()?)?
        .statement()?;
    assert!(!skip
        .sql()
        .split(" RETURNING")
        .next()
        .unwrap()
        .contains("row_version"));
    assert_eq!(
        Child::delete(Child::id()?, &id)?.expect_version(id).err(),
        Some(BuildError::NoLockVersion)
    );
    Ok(())
}

#[test]
fn edits_use_the_loaded_version_and_deletes_only_compare() -> Result<(), BuildError> {
    let row = Draft {
        id: Id::new(5).unwrap(),
        revision: Id::new(2).unwrap(),
        published: false,
    };
    let edit = || row.edit(Draft::id()?);
    assert!(edit()?
        .set(Draft::published()?, &false)?
        .into_update()
        .is_none());
    let tracked = edit()?
        .set(Draft::published()?, &true)?
        .into_update()
        .unwrap()
        .statement()?;
    let change = Draft::update(Draft::id()?, &row.id)?
        .expect_version(row.revision)?
        .set(Draft::published()?, &true)?
        .statement()?;
    assert_eq!(tracked.sql(), change.sql());
    assert_eq!(tracked.bindings(), change.bindings());
    assert!(tracked
        .sql()
        .contains(r#""row_version" = "row_version" + 1 WHERE "id" = $2 AND "row_version" = $3"#));
    assert_eq!(tracked.bindings()[2], Some(b"2".to_vec()));
    let delete = Draft::delete(Draft::id()?, &row.id)?
        .expect_version(row.revision)?
        .bulk_statement()?;
    assert_eq!(
        delete.sql(),
        r#"DELETE FROM "public"."drafts" WHERE "id" = $1 AND "row_version" = $2"#
    );
    Ok(())
}

#[test]
fn update_places_the_scope_and_version_after_assignments() -> Result<(), BuildError> {
    let id = Id::new(5).unwrap();
    let parent = Id::new(8).unwrap();
    let version = Id::new(2).unwrap();
    let update = Child::update(Child::id()?, &id)?
        .filter(Child::parent()?, &parent)?
        .optimistic_lock(Child::version()?, version)?
        .set_null(Child::memo()?)?
        .statement()?;
    assert_eq!(
        update.sql(),
        r#"UPDATE "records"."children" SET "memo" = $1, "version" = "version" + 1 WHERE "id" = $2 AND "parent_id" = $3 AND "version" = $4 RETURNING "id", "parent_id", "title", "memo", "version""#
    );
    assert_eq!(
        update.bindings(),
        [
            None,
            Some(b"5".to_vec()),
            Some(b"8".to_vec()),
            Some(b"2".to_vec())
        ]
    );
    Ok(())
}

#[test]
fn invalid_changes_fail_before_execution() -> Result<(), BuildError> {
    let id = Id::new(1).unwrap();
    assert_eq!(
        Child::insert()?.statement().err(),
        Some(BuildError::EmptyWrite)
    );
    assert_eq!(
        Child::update(Child::id()?, &id)?.statement().err(),
        Some(BuildError::EmptyWrite)
    );
    assert_eq!(
        Child::insert()?.set_null(Child::title()?).err(),
        Some(BuildError::NotNullable)
    );
    assert_eq!(
        Child::insert()?.set(Column::new("missing")?, &id).err(),
        Some(BuildError::UnknownColumn)
    );
    assert_eq!(
        Child::insert()?
            .set(Child::id()?, &id)?
            .set(Child::id()?, &id)
            .err(),
        Some(BuildError::DuplicateColumn)
    );
    assert_eq!(
        Child::update(Child::id()?, &id)?
            .filter(Child::id()?, &id)
            .err(),
        Some(BuildError::DuplicateColumn)
    );
    assert_eq!(
        Child::update(Child::id()?, &id)?
            .optimistic_lock(Child::version()?, id)?
            .set(Child::version()?, &id)?
            .statement()
            .err(),
        Some(BuildError::DuplicateColumn)
    );
    for (value, code) in [
        ("invalid", FieldCode::InvalidValue),
        ("0123456789012345678901234", FieldCode::TooLong),
    ] {
        let text = Text::parse(value.as_bytes(), 40).unwrap();
        assert_eq!(
            Child::insert()?.set(Child::title()?, &text).err(),
            Some(BuildError::InvalidValue {
                column: "title",
                code
            })
        );
    }
    Ok(())
}

#[test]
fn assignments_and_conditions_share_the_binding_budget() -> Result<(), BuildError> {
    const NAMES: &[&str] = &[
        "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p", "q",
    ];
    let table = super::Table::<Child>::new("public", "wide", NAMES)?;
    let mut change = super::Update::new(table, Column::new("q")?, &1i64)?;
    for &name in &NAMES[..16] {
        change = change.set(Column::new(name)?, &2i64)?;
    }
    assert_eq!(change.statement().err(), Some(BuildError::TooManyBindings));
    Ok(())
}

#[test]
fn constraint_declarations_are_unambiguous_and_keep_the_statement_intact() -> Result<(), BuildError>
{
    use super::ConstraintKind;
    let rule = ConstraintKind::ForeignKey;
    let id = Id::new(3).unwrap();
    let insert = || Child::insert()?.set(Child::parent()?, &id);
    let plain = insert()?.statement()?;
    let mapped = insert()?
        .constraint(rule, Child::parent()?, "fk_child")?
        .statement()?;
    assert_eq!(plain.sql(), mapped.sql());
    assert_eq!(plain.bindings(), mapped.bindings());
    assert_eq!(
        insert()?
            .constraint(rule, Child::parent()?, "bad name")
            .err(),
        Some(BuildError::InvalidIdentifier)
    );
    assert_eq!(
        insert()?
            .constraint(rule, Column::<Child, Id>::new("other")?, "fk_child")
            .err(),
        Some(BuildError::UnknownColumn)
    );
    assert_eq!(
        insert()?
            .constraint(rule, Child::parent()?, "fk_child")?
            .constraint(rule, Child::id()?, "fk_child")
            .err(),
        Some(BuildError::DuplicateConstraint)
    );
    Ok(())
}

fn original() -> Child {
    Child {
        id: Id::new(4).unwrap(),
        parent: Id::new(7).unwrap(),
        title: Text::parse(b"original", 24).unwrap(),
        memo: None,
        version: Id::new(3).unwrap(),
    }
}

#[test]
fn reset_defaults_keep_scopes_and_do_not_bind_values() -> Result<(), BuildError> {
    let row = original();
    let update = || Parent::children()?.update_by_key(row.parent, Child::id()?, &row.id);
    let statement = update()?
        .set_default(Child::title()?)?
        .set_null(Child::memo()?)?
        .optimistic_lock(Child::version()?, row.version)?
        .bulk_statement()?;
    assert_eq!(
        statement.sql(),
        r#"UPDATE "records"."children" SET "memo" = $1, "title" = DEFAULT, "version" = "version" + 1 WHERE "id" = $2 AND "parent_id" = $3 AND "version" = $4"#
    );
    assert_eq!(
        statement.bindings(),
        [
            None,
            Some(b"4".to_vec()),
            Some(b"7".to_vec()),
            Some(b"3".to_vec())
        ]
    );
    assert_eq!(
        update()?.set_default(Child::parent()?).err(),
        Some(BuildError::ProtectedColumn)
    );
    assert_eq!(
        update()?
            .set_default(Child::memo()?)?
            .set_null(Child::memo()?)
            .err(),
        Some(BuildError::DuplicateColumn)
    );
    assert_eq!(
        update()?
            .set_null(Child::memo()?)?
            .set_default(Child::memo()?)
            .err(),
        Some(BuildError::DuplicateColumn)
    );
    assert_eq!(
        update()?
            .set_default(Child::version()?)?
            .optimistic_lock(Child::version()?, row.version)?
            .statement()
            .err(),
        Some(BuildError::DuplicateColumn)
    );
    Ok(())
}

#[test]
fn edits_track_default_until_replaced_by_an_original_value() -> Result<(), BuildError> {
    let row = original();
    let edit = row
        .edit(Child::id()?)?
        .set(Child::title()?, &Text::parse(b"draft", 24).unwrap())?
        .set_default(Child::title()?)?
        .set_default(Child::memo()?)?;
    assert!(edit.changed(&Child::title()?));
    let edit = edit.set(Child::title()?, &row.title)?;
    assert!(!edit.changed(&Child::title()?));
    assert!(edit.has_changes());
    assert!(edit.set_null(Child::memo()?)?.into_update().is_none());
    Ok(())
}

#[test]
fn edits_compare_with_snapshot_and_drop_reverted_values() -> Result<(), BuildError> {
    let mut record = original();
    let draft = Text::parse(b"draft", 24).unwrap();
    let edit = record
        .edit(Child::id()?)?
        .optimistic_lock(Child::version()?)?
        .set(Child::title()?, &draft)?
        .set(Child::memo()?, &draft)?;
    assert!(edit.has_changes());
    assert!(edit.changed(&Child::title()?));
    let edit = edit
        .set(Child::title()?, &record.title)?
        .set_null(Child::memo()?)?;
    assert!(!edit.has_changes());
    assert!(edit.into_update().is_none());

    record.memo = Some(draft.clone());
    let edit = record
        .edit(Child::id()?)?
        .set(Child::title()?, &draft)?
        .set(Child::title()?, &Text::parse(b"final", 24).unwrap())?
        .set_null(Child::memo()?)?
        .optimistic_lock(Child::version()?)?;
    assert!(!edit.changed(&Child::parent()?));
    let statement = edit.into_update().unwrap().statement()?;
    assert_eq!(
        statement.sql(),
        r#"UPDATE "records"."children" SET "title" = $1, "memo" = $2, "version" = "version" + 1 WHERE "id" = $3 AND "version" = $4 RETURNING "id", "parent_id", "title", "memo", "version""#
    );
    assert_eq!(
        statement.bindings(),
        [
            Some(b"final".to_vec()),
            None,
            Some(b"4".to_vec()),
            Some(b"3".to_vec())
        ]
    );
    assert_eq!(record.title.as_bytes(), b"original");
    assert_eq!(record.memo, Some(draft));
    Ok(())
}

#[test]
fn edited_records_reject_unreadable_keys_and_protected_assignments() -> Result<(), BuildError> {
    let record = original();
    let edit = || record.edit(Child::id()?);
    assert_eq!(record.edit(Child::memo()?).err(), Some(BuildError::NullKey));
    assert_eq!(
        record.edit(Column::<Child, Id>::new("id")?).err(),
        Some(BuildError::MissingReader)
    );
    assert_eq!(
        edit()?.set(Child::id()?, &record.parent).err(),
        Some(BuildError::ProtectedColumn)
    );
    let update = edit()?
        .set(Child::memo()?, &Text::parse(b"edited", 10).unwrap())?
        .into_update()
        .unwrap();
    assert_eq!(
        update
            .set(Column::mapped("alias", "id")?, &record.parent)
            .err(),
        Some(BuildError::ProtectedColumn)
    );
    assert_eq!(
        edit()?
            .set(Child::version()?, &record.parent)?
            .optimistic_lock(Child::version()?)
            .err(),
        Some(BuildError::ProtectedColumn)
    );
    assert_eq!(
        edit()?
            .optimistic_lock(Child::version()?)?
            .set(Child::version()?, &record.parent)
            .err(),
        Some(BuildError::ProtectedColumn)
    );
    assert_eq!(
        edit()?.set_null(Child::title()?).err(),
        Some(BuildError::NotNullable)
    );
    assert_eq!(
        edit()?
            .set(Child::title()?, &Text::parse(b"invalid", 24).unwrap())
            .err(),
        Some(BuildError::InvalidValue {
            column: "title",
            code: FieldCode::InvalidValue
        })
    );
    Ok(())
}

#[test]
fn deletes_bind_the_entire_scope_and_preserve_the_removed_version() -> Result<(), BuildError> {
    let record = original();
    let delete = || Child::delete(Child::id()?, &record.id);
    let stmt = delete()?
        .filter(Child::parent()?, &record.parent)?
        .optimistic_lock(Child::version()?, record.version)?
        .statement()?;
    assert_eq!(
        stmt.sql(),
        r#"DELETE FROM "records"."children" WHERE "id" = $1 AND "parent_id" = $2 AND "version" = $3 RETURNING "id", "parent_id", "title", "memo", "version""#
    );
    assert_eq!(
        stmt.bindings(),
        [
            Some(b"4".to_vec()),
            Some(b"7".to_vec()),
            Some(b"3".to_vec())
        ]
    );
    assert_eq!(
        delete()?.filter(Child::id()?, &record.id).err(),
        Some(BuildError::DuplicateColumn)
    );
    assert_eq!(
        delete()?.filter(Column::new("missing")?, &record.id).err(),
        Some(BuildError::UnknownColumn)
    );
    assert_eq!(
        delete()?
            .optimistic_lock(Child::version()?, record.version)?
            .optimistic_lock(Child::parent()?, record.parent)
            .err(),
        Some(BuildError::DuplicateColumn)
    );
    Ok(())
}

#[test]
fn batch_uses_the_first_column_order_and_binds_nulls() -> Result<(), BuildError> {
    use super::Insert;
    let title = Text::parse(b"Hi ' $1; --", 24).unwrap();
    let first = Child::insert()?
        .set(Child::title()?, &title)?
        .set_null(Child::memo()?)?
        .on_conflict_do_nothing(Child::title()?)?;
    let second = Child::insert()?
        .set(Child::memo()?, &Text::parse(b"x", 10).unwrap())?
        .set(Child::title()?, &Text::parse(b"y", 24).unwrap())?
        .on_conflict_do_nothing(Child::title()?)?;
    let batch = Insert::batch(vec![first, second])?;
    assert_eq!(batch.len(), 1);
    assert_eq!(
        batch[0].sql(),
        r#"INSERT INTO "records"."children" ("title", "memo") VALUES ($1, $2), ($3, $4) ON CONFLICT ("title") DO NOTHING"#
    );
    assert_eq!(
        batch[0].bindings(),
        [
            Some(title.into_bytes()),
            None,
            Some(b"y".to_vec()),
            Some(b"x".to_vec())
        ]
    );
    Ok(())
}

#[test]
fn batches_restart_numbering_at_the_binding_limit() -> Result<(), BuildError> {
    use super::Insert;
    assert!(Insert::<Parent>::batch(vec![])?.is_empty());
    let mut rows = Vec::new();
    for n in 1..=17 {
        rows.push(Parent::insert()?.set(Parent::key()?, &Id::new(n).unwrap())?);
    }
    let batch = Insert::batch(rows)?;
    assert_eq!(batch.len(), 2);
    assert_eq!(batch[0].bindings().len(), 16);
    assert!(batch[0].sql().ends_with("($15), ($16)"));
    assert!(batch[1].sql().ends_with("VALUES ($1)"));
    assert_eq!(batch[1].bindings(), [Some(b"17".to_vec())]);
    Ok(())
}

#[test]
fn batches_reject_inconsistent_rows_sources_and_invalid_bindings() -> Result<(), BuildError> {
    use super::{ConstraintKind, Insert, Table};
    let id = Id::new(9).unwrap();
    let row = || Child::insert()?.set(Child::parent()?, &id);
    for other in [
        Child::insert()?,
        Child::insert()?.set(Child::id()?, &id)?,
        Insert::new(Table::new("other", "children", Child::COLUMNS)?).set(Child::parent()?, &id)?,
        row()?.on_conflict_do_nothing(Child::parent()?)?,
        row()?.constraint(ConstraintKind::ForeignKey, Child::parent()?, "fk")?,
    ] {
        assert_eq!(
            Insert::batch(vec![row()?, other]).err(),
            Some(BuildError::InconsistentBatch { row: 1 })
        );
    }
    assert_eq!(
        Insert::batch(vec![Child::insert()?]).err(),
        Some(BuildError::EmptyWrite)
    );
    let lookup =
        Child::insert()?.set_from(Child::parent()?, Parent::table()?, Parent::key()?, &id)?;
    assert_eq!(
        Insert::batch(vec![row()?, lookup]).err(),
        Some(BuildError::BatchSource)
    );
    model! { struct Long("messages") { body: Text(9000) } }
    let long =
        |len| Long::insert()?.set(Long::body()?, &Text::parse(&vec![b'a'; len], 9000).unwrap());
    assert!(Insert::batch(vec![long(8192)?]).is_ok());
    assert_eq!(
        Insert::batch(vec![long(8193)?]).err(),
        Some(BuildError::InvalidBinding)
    );
    Ok(())
}

#[test]
fn bulk_update_and_delete_preserve_all_scopes_without_returning() -> Result<(), BuildError> {
    let id = Id::new(5).unwrap();
    let version = Id::new(2).unwrap();
    let change = Child::update(Child::parent()?, &id)?
        .optimistic_lock(Child::version()?, version)?
        .set_null(Child::memo()?)?
        .bulk_statement()?;
    assert_eq!(
        change.sql(),
        r#"UPDATE "records"."children" SET "memo" = $1, "version" = "version" + 1 WHERE "parent_id" = $2 AND "version" = $3"#
    );
    assert_eq!(
        change.bindings(),
        [None, Some(b"5".to_vec()), Some(b"2".to_vec())]
    );
    let remove = Child::delete(Child::parent()?, &id)?
        .optimistic_lock(Child::version()?, version)?
        .bulk_statement()?;
    assert_eq!(
        remove.sql(),
        r#"DELETE FROM "records"."children" WHERE "parent_id" = $1 AND "version" = $2"#
    );
    assert_eq!(remove.bindings(), &change.bindings()[1..]);
    Ok(())
}

#[test]
fn upsert_targets_mapped_keys_and_replaces_only_explicit_fields() -> Result<(), BuildError> {
    use super::{Conflict, Insert};
    let row = |id| {
        let policy = Conflict::on(Child::parent()?)
            .and(Child::id()?)?
            .where_null(Child::memo()?)?
            .replace(Child::title()?)?;
        Child::insert()?
            .on_conflict(policy)?
            .set(Child::parent()?, &Id::new(2).unwrap())?
            .set(Child::id()?, &Id::new(id).unwrap())?
            .set(Child::title()?, &Text::parse(b"revised", 24).unwrap())?
            .set_null(Child::memo()?)
    };
    let single = row(3)?.statement()?;
    assert_eq!(
        single.sql(),
        r#"INSERT INTO "records"."children" AS pack_target ("parent_id", "id", "title", "memo") VALUES ($1, $2, $3, $4) ON CONFLICT ("parent_id", "id") WHERE "memo" IS NULL DO UPDATE SET "title" = EXCLUDED."title" WHERE pack_target."memo" IS NULL AND EXCLUDED."memo" IS NULL RETURNING "id", "parent_id", "title", "memo", "version""#
    );
    assert_eq!(
        single.bindings(),
        [
            Some(b"2".to_vec()),
            Some(b"3".to_vec()),
            Some(b"revised".to_vec()),
            None
        ]
    );
    let batch = Insert::batch(vec![row(3)?, row(4)?])?;
    assert_eq!(batch.len(), 1);
    assert!(batch[0].sql().contains("($5, $6, $7, $8) ON CONFLICT"));
    assert!(batch[0].sql().ends_with(r#"AND EXCLUDED."memo" IS NULL"#));
    assert_eq!(batch[0].bindings().len(), 8);
    let skip = Conflict::on(Child::id()?)
        .and(Child::parent()?)?
        .where_not_null(Child::memo()?)?;
    let skipped = Child::insert()?
        .set_null(Child::memo()?)?
        .on_conflict(skip)?
        .statement()?;
    assert!(skipped
        .sql()
        .contains(r#"ON CONFLICT ("id", "parent_id") WHERE "memo" IS NOT NULL DO NOTHING"#));
    Ok(())
}

#[test]
fn upserts_reject_missing_values_and_conflicting_or_protected_columns() -> Result<(), BuildError> {
    use super::{Conflict, Insert};
    let key = || Ok::<_, BuildError>(Conflict::on(Child::id()?));
    assert_eq!(
        key()?.and(Child::id()?).err(),
        Some(BuildError::DuplicateColumn)
    );
    assert_eq!(
        key()?.replace(Child::id()?).err(),
        Some(BuildError::ProtectedColumn)
    );
    assert_eq!(
        key()?.replace(Child::title()?)?.and(Child::title()?).err(),
        Some(BuildError::ProtectedColumn)
    );
    assert_eq!(
        key()?
            .where_null(Child::memo()?)?
            .replace(Child::memo()?)
            .err(),
        Some(BuildError::ProtectedColumn)
    );
    assert_eq!(
        key()?
            .replace(Child::memo()?)?
            .where_null(Child::memo()?)
            .err(),
        Some(BuildError::ProtectedColumn)
    );
    assert_eq!(
        key()?
            .where_null(Child::memo()?)?
            .where_not_null(Child::memo()?)
            .err(),
        Some(BuildError::DuplicatePredicate)
    );
    assert_eq!(
        key()?
            .replace(Child::memo()?)?
            .replace(Child::memo()?)
            .err(),
        Some(BuildError::DuplicateColumn)
    );
    assert_eq!(
        Child::insert()?
            .on_conflict(key()?)?
            .on_conflict(key()?)
            .err(),
        Some(BuildError::DuplicateColumn)
    );
    let unknown = Column::<Child, Id>::new("unknown")?;
    assert_eq!(
        Child::insert()?.on_conflict(key()?.replace(unknown)?).err(),
        Some(BuildError::UnknownColumn)
    );
    let upsert = || Child::insert()?.on_conflict(key()?.replace(Child::memo()?)?);
    let id = Id::new(3).unwrap();
    assert_eq!(
        upsert()?.set(Child::id()?, &id)?.statement().err(),
        Some(BuildError::MissingAssignment { column: "memo" })
    );
    assert_eq!(
        Insert::batch(vec![upsert()?.set_null(Child::memo()?)?]).err(),
        Some(BuildError::MissingAssignment { column: "id" })
    );
    let update = upsert()?.set(Child::id()?, &id)?.set_null(Child::memo()?)?;
    let skip = Child::insert()?
        .set(Child::id()?, &id)?
        .set_null(Child::memo()?)?
        .on_conflict(key()?)?;
    assert_eq!(
        Insert::batch(vec![update, skip]).err(),
        Some(BuildError::InconsistentBatch { row: 1 })
    );
    Ok(())
}

#[test]
fn repeated_upsert_keys_are_checked_across_chunks_with_partial_scope() -> Result<(), BuildError> {
    use super::{Conflict, Insert};
    let row = |id, archived| {
        let policy = Conflict::on(Child::id()?)
            .where_null(Child::memo()?)?
            .replace(Child::title()?)?;
        let change = Child::insert()?
            .set(Child::id()?, &Id::new(id).unwrap())?
            .set(Child::title()?, &Text::parse(b"item", 4).unwrap())?
            .on_conflict(policy)?;
        if archived {
            change.set(Child::memo()?, &Text::parse(b"old", 3).unwrap())
        } else {
            change.set_null(Child::memo()?)
        }
    };
    let mut rows = vec![row(1, false)?, row(1, true)?, row(1, true)?];
    for id in 2..=3 {
        rows.push(row(id, false)?);
    }
    rows.push(row(1, false)?);
    assert_eq!(
        Insert::batch(rows).err(),
        Some(BuildError::DuplicateConflictKey { row: 5 })
    );
    let skip = || {
        Child::insert()?
            .set(Child::id()?, &Id::new(1).unwrap())?
            .on_conflict_do_nothing(Child::id()?)
    };
    assert_eq!(Insert::batch(vec![skip()?, skip()?])?.len(), 1);
    Ok(())
}

#[test]
fn upsert_replacements_include_explicit_null_and_keep_binding_order() -> Result<(), BuildError> {
    use super::Conflict;
    let policy = Conflict::on(Child::id()?)
        .replace(Child::title()?)?
        .replace(Child::memo()?)?;
    let sql = Child::insert()?
        .set_null(Child::memo()?)?
        .set(Child::id()?, &Id::new(1).unwrap())?
        .set(Child::title()?, &Text::parse(b"edition", 24).unwrap())?
        .on_conflict(policy)?
        .statement()?;
    assert!(sql.sql().contains(
        r#"DO UPDATE SET "title" = EXCLUDED."title", "memo" = EXCLUDED."memo" RETURNING"#
    ));
    assert_eq!(
        sql.bindings(),
        [None, Some(b"1".to_vec()), Some(b"edition".to_vec())]
    );
    Ok(())
}

#[test]
fn batch_returning_uses_the_model_projection_after_the_conflict_clause() -> Result<(), BuildError> {
    use super::{Conflict, Insert};
    let mut rows = Vec::new();
    for n in 1..=9 {
        let row = Child::insert()?
            .set(Child::id()?, &Id::new(n).unwrap())?
            .set_null(Child::memo()?)?
            .on_conflict(Conflict::on(Child::id()?).replace(Child::memo()?)?)?;
        rows.push(row);
    }
    let statements = Insert::batch_returning(rows)?;
    assert_eq!(statements.len(), 2);
    for sql in &statements {
        assert!(sql.sql().ends_with(r#"ON CONFLICT ("id") DO UPDATE SET "memo" = EXCLUDED."memo" RETURNING "id", "parent_id", "title", "memo", "version""#));
    }
    assert_eq!(statements[0].bindings().len(), 16);
    assert_eq!(statements[1].bindings(), [Some(b"9".to_vec()), None]);
    Ok(())
}

#[test]
fn association_inserts_take_the_key_from_the_declared_parent() -> Result<(), BuildError> {
    let p = Parent {
        key: Id::new(41).unwrap(),
    };
    let text = Text::parse(b"Child's $1", 24).unwrap();
    let row = Parent::children()?
        .insert(&p)?
        .set(Child::title()?, &text)?
        .statement()?;
    assert_eq!(
        row.sql(),
        r#"INSERT INTO "records"."children" ("parent_id", "title") VALUES ($1, $2) RETURNING "id", "parent_id", "title", "memo", "version""#
    );
    assert_eq!(
        row.bindings(),
        [Some(b"41".to_vec()), Some(text.as_bytes().to_vec())]
    );

    let by_key = Parent::children()?
        .insert_by_key(p.key)?
        .set(Child::title()?, &text)?
        .statement()?;
    assert_eq!(
        by_key.sql(),
        r#"INSERT INTO "records"."children" ("parent_id", "title") SELECT "parent_key", $2 FROM "public"."parents" WHERE "parent_key" = $1 RETURNING "id", "parent_id", "title", "memo", "version""#
    );
    assert_eq!(by_key.bindings(), row.bindings());
    Ok(())
}

#[test]
fn association_inserts_require_the_owner_in_conflict_keys() -> Result<(), BuildError> {
    use super::{Conflict, Insert};
    let p = Parent {
        key: Id::new(41).unwrap(),
    };
    let child = Id::new(2).unwrap();
    let build = || Parent::children()?.insert(&p)?.set(Child::id()?, &child);
    assert_eq!(
        build()?.set(Child::parent()?, &child).err(),
        Some(BuildError::ProtectedColumn)
    );
    assert_eq!(
        build()?.on_conflict_do_nothing(Child::id()?).err(),
        Some(BuildError::ProtectedColumn)
    );
    let transformed = Conflict::on_lower(Column::<Child, Text>::new("parent_id")?);
    assert_eq!(
        build()?.on_conflict(transformed).err(),
        Some(BuildError::ProtectedColumn)
    );
    let move_owner = Conflict::on(Child::id()?).replace(Child::parent()?)?;
    assert_eq!(
        Parent::children()?
            .insert_by_key(p.key)?
            .on_conflict(move_owner)
            .err(),
        Some(BuildError::ProtectedColumn)
    );
    let scoped = Conflict::on(Child::parent()?)
        .and(Child::id()?)?
        .replace(Child::memo()?)?;
    let row = build()?.set_null(Child::memo()?)?.on_conflict(scoped)?;
    let statements = Insert::batch(vec![row])?;
    assert!(statements[0]
        .sql()
        .contains(r#"ON CONFLICT ("parent_id", "id") DO UPDATE SET "memo" = EXCLUDED."memo""#));
    Ok(())
}

#[test]
fn association_update_keeps_the_parent_scope_and_lock() -> Result<(), BuildError> {
    let p = Id::new(41).unwrap();
    let id = Id::new(7).unwrap();
    let version = Id::new(2).unwrap();
    let reversed = crate::RecordKey::pair(Child::id()?, Child::parent()?)?;
    assert!(matches!(
        Parent::children()?.insert_with_key(&Parent { key: p }, &reversed, id),
        Err(BuildError::ProtectedColumn)
    ));
    let update = || Parent::children()?.update_by_key(p, Child::id()?, &id);
    assert_eq!(
        update()?.set(Child::id()?, &p).err(),
        Some(BuildError::ProtectedColumn)
    );
    let statement = update()?
        .optimistic_lock(Child::version()?, version)?
        .set_null(Child::memo()?)?
        .statement()?;
    assert_eq!(
        statement.sql(),
        r#"UPDATE "records"."children" SET "memo" = $1, "version" = "version" + 1 WHERE "id" = $2 AND "parent_id" = $3 AND "version" = $4 RETURNING "id", "parent_id", "title", "memo", "version""#
    );
    assert_eq!(
        statement.bindings(),
        [
            None,
            Some(b"7".to_vec()),
            Some(b"41".to_vec()),
            Some(b"2".to_vec())
        ]
    );
    let alias = Column::mapped("different_field", "parent_id")?;
    assert_eq!(
        update()?.set(alias, &id).err(),
        Some(BuildError::ProtectedColumn)
    );
    assert_eq!(
        update()?.optimistic_lock(Child::parent()?, id).err(),
        Some(BuildError::DuplicateColumn)
    );
    assert_eq!(
        Parent::children()?
            .update_by_key(p, Child::parent()?, &id)
            .err(),
        Some(BuildError::DuplicateColumn)
    );
    Ok(())
}

#[test]
fn association_writes_set_nullable_links_and_prevent_detaching() -> Result<(), BuildError> {
    let p = Parent {
        key: Id::new(41).unwrap(),
    };
    let row = Parent::loans()?.insert(&p)?.statement()?;
    assert!(row.sql().contains(r#"("reader_id") VALUES ($1)"#));
    assert_eq!(row.bindings(), [Some(b"41".to_vec())]);
    let update = Parent::loans()?.update_by_key(p.key, Loan::id()?, &Id::new(7).unwrap())?;
    assert_eq!(
        update.set_null(Loan::reader()?).err(),
        Some(BuildError::ProtectedColumn)
    );
    Ok(())
}

mod association_changes {
    use super::*;

    model! {
        struct Profile("records", "profiles") {
            id: Id,
            owner_id: Option<Id> => "holder",
            active: bool,
            version: Id,
        }
    }
    associations! { has_one Parent::profile(key) => Profile::owner(owner_id?); }

    fn parent() -> Parent {
        Parent {
            key: Id::new(41).unwrap(),
        }
    }

    #[test]
    fn singular_inserts_use_the_mapped_parent_and_child_keys() -> Result<(), BuildError> {
        let owner = parent();
        let immediate = Parent::profile()?
            .insert(&owner)?
            .set(Profile::active()?, &true)?
            .statement()?;
        let checked = Parent::profile()?
            .insert_by_key(owner.key)?
            .set(Profile::active()?, &true)?
            .statement()?;
        assert_eq!(
            immediate.sql(),
            r#"INSERT INTO "records"."profiles" ("holder", "active") VALUES ($1, $2) RETURNING "id", "holder", "active", "version""#
        );
        assert_eq!(
            checked.sql(),
            r#"INSERT INTO "records"."profiles" ("holder", "active") SELECT "parent_key", $2 FROM "public"."parents" WHERE "parent_key" = $1 RETURNING "id", "holder", "active", "version""#
        );
        assert_eq!(checked.bindings(), immediate.bindings());
        assert_eq!(checked.bindings()[0], Some(b"41".to_vec()));
        Ok(())
    }

    #[test]
    fn singular_update_and_delete_can_guard_the_current_child() -> Result<(), BuildError> {
        let owner = parent();
        let id = Id::new(9).unwrap();
        let version = Id::new(3).unwrap();
        for change in [
            Parent::profile()?.update(&owner)?,
            Parent::profile()?.update_by_key(owner.key)?,
        ] {
            let row = change
                .filter(Profile::id()?, &id)?
                .optimistic_lock(Profile::version()?, version)?
                .set(Profile::active()?, &false)?
                .statement()?;
            assert_eq!(
                row.sql(),
                r#"UPDATE "records"."profiles" SET "active" = $1, "version" = "version" + 1 WHERE "holder" = $2 AND "id" = $3 AND "version" = $4 RETURNING "id", "holder", "active", "version""#
            );
            assert_eq!(
                &row.bindings()[1..],
                [
                    Some(b"41".to_vec()),
                    Some(b"9".to_vec()),
                    Some(b"3".to_vec())
                ]
            );
        }
        for remove in [
            Parent::profile()?.delete(&owner)?,
            Parent::profile()?.delete_by_key(owner.key)?,
        ] {
            let row = remove.filter(Profile::id()?, &id)?.statement()?;
            assert_eq!(
                row.sql(),
                r#"DELETE FROM "records"."profiles" WHERE "holder" = $1 AND "id" = $2 RETURNING "id", "holder", "active", "version""#
            );
            assert_eq!(row.bindings(), [Some(b"41".to_vec()), Some(b"9".to_vec())]);
        }
        Ok(())
    }

    #[test]
    fn singular_changes_cannot_redirect_or_detach_an_owner() -> Result<(), BuildError> {
        let owner = parent();
        let other = Id::new(8).unwrap();
        let change = || Parent::profile()?.update(&owner);
        assert_eq!(change()?.statement().err(), Some(BuildError::EmptyWrite));
        assert_eq!(
            change()?.set_null(Profile::owner_id()?).err(),
            Some(BuildError::ProtectedColumn)
        );
        let alias = Column::mapped("other", "holder")?;
        assert_eq!(
            change()?.set(alias, &other).err(),
            Some(BuildError::ProtectedColumn)
        );
        assert_eq!(
            change()?.optimistic_lock(Profile::owner_id()?, other).err(),
            Some(BuildError::DuplicateColumn)
        );
        assert_eq!(
            Parent::profile()?
                .insert(&owner)?
                .set(Profile::owner_id()?, &other)
                .err(),
            Some(BuildError::ProtectedColumn)
        );
        assert_eq!(
            Parent::profile()?
                .insert_by_key(owner.key)?
                .on_conflict_do_nothing(Profile::id()?)
                .err(),
            Some(BuildError::ProtectedColumn)
        );
        Ok(())
    }

    #[test]
    fn collection_delete_requires_both_keys_and_preserves_version() -> Result<(), BuildError> {
        let key = parent().key;
        let id = Id::new(4).unwrap();
        let version = Id::new(2).unwrap();
        let row = Parent::children()?
            .delete_by_key(key, Child::id()?, &id)?
            .optimistic_lock(Child::version()?, version)?
            .statement()?;
        assert_eq!(
            row.sql(),
            r#"DELETE FROM "records"."children" WHERE "id" = $1 AND "parent_id" = $2 AND "version" = $3 RETURNING "id", "parent_id", "title", "memo", "version""#
        );
        assert_eq!(
            row.bindings(),
            [
                Some(b"4".to_vec()),
                Some(b"41".to_vec()),
                Some(b"2".to_vec())
            ]
        );
        assert_eq!(
            Parent::loans()?
                .delete_by_key(key, Loan::reader()?, &id)
                .err(),
            Some(BuildError::DuplicateColumn)
        );
        Ok(())
    }
}

mod membership {
    use super::*;
    use crate::Insert;

    model! { struct Label("labels") { code: Id } }

    fn valid_key(value: &Id) -> Result<(), FieldCode> {
        if value.get() == 99 {
            Err(FieldCode::InvalidId)
        } else {
            Ok(())
        }
    }

    model! {
        struct Link("catalog", "links") {
            #[validate(valid_key)]
            item: Id => "item_id",
            #[validate(valid_key)]
            label: Id => "label_id",
            active: bool,
            version: Id,
        }
    }
    associations! {
        has_many Parent::links(key) => Link::parent(item);
        has_many Label::links(code) => Link::tag(label);
    }

    fn id(n: i64) -> Id {
        Id::new(n).unwrap()
    }

    #[test]
    fn through_binds_two_mapped_keys_in_both_directions() -> Result<(), BuildError> {
        let parent = Parent { key: id(27) };
        let label = Label { code: id(8) };
        let links = Parent::links()?.through(Link::tag()?);
        let row = links.attach(&parent, &label)?.statement()?;
        assert_eq!(
            row.sql(),
            r#"INSERT INTO "catalog"."links" ("item_id", "label_id") VALUES ($1, $2) RETURNING "item_id", "label_id", "active", "version""#
        );
        assert_eq!(row.bindings(), [Some(b"27".to_vec()), Some(b"8".to_vec())]);
        let reverse = Label::links()?.through(Link::parent()?);
        let removal = reverse.detach(&label, &parent)?.statement()?;
        assert_eq!(
            removal.sql(),
            r#"DELETE FROM "catalog"."links" WHERE "label_id" = $1 AND "item_id" = $2 RETURNING "item_id", "label_id", "active", "version""#
        );
        assert_eq!(
            removal.bindings(),
            [Some(b"8".to_vec()), Some(b"27".to_vec())]
        );
        assert_eq!(
            links.detach_by_keys(id(27), id(8))?.statement()?.bindings(),
            row.bindings()
        );
        let edit = links
            .update_link(&parent, &label)?
            .set(Link::active()?, &true)?
            .optimistic_lock(Link::version()?, id(1))?
            .statement()?;
        assert_eq!(
            edit.sql(),
            r#"UPDATE "catalog"."links" SET "active" = $1, "version" = "version" + 1 WHERE "item_id" = $2 AND "label_id" = $3 AND "version" = $4 RETURNING "item_id", "label_id", "active", "version""#
        );
        assert_eq!(&edit.bindings()[1..3], row.bindings());
        Ok(())
    }

    #[test]
    fn through_protects_each_endpoint_and_allows_link_metadata() -> Result<(), BuildError> {
        let links = Parent::links()?.through(Link::tag()?);
        for name in ["item_id", "label_id"] {
            let column = || Column::mapped("alias", name);
            let change = || links.update_link_by_keys(id(4), id(9));
            let new = || links.attach_by_keys(id(4), id(9));
            assert_eq!(
                change()?.set(column()?, &id(3)).err(),
                Some(BuildError::ProtectedColumn)
            );
            assert_eq!(
                change()?.set_null(column()?.nullable()).err(),
                Some(BuildError::ProtectedColumn)
            );
            assert_eq!(
                change()?.optimistic_lock(column()?, id(2)).err(),
                Some(BuildError::DuplicateColumn)
            );
            assert_eq!(
                new()?.set(column()?, &id(1)).err(),
                Some(BuildError::ProtectedColumn)
            );
            assert_eq!(
                new()?.on_conflict_do_nothing(column()?).err(),
                Some(BuildError::ProtectedColumn)
            );
        }
        let mut batch = Vec::new();
        for key in [4, 5] {
            batch.push(
                links
                    .attach_by_keys(id(key), id(4))?
                    .set(Link::active()?, &true)?
                    .on_conflict(links.link_key()?.replace(Link::active()?)?)?,
            );
        }
        let statements = Insert::batch(batch)?;
        assert_eq!(statements.len(), 1);
        assert!(statements[0].sql().ends_with(
            r#"ON CONFLICT ("item_id", "label_id") DO UPDATE SET "active" = EXCLUDED."active""#
        ));
        Ok(())
    }

    #[test]
    fn through_preserves_declared_validators_on_both_keys() -> Result<(), BuildError> {
        let links = Parent::links()?.through(Link::tag()?);
        for (first, second, column) in [(99, 1, "item_id"), (1, 99, "label_id")] {
            assert_eq!(
                links.attach_by_keys(id(first), id(second)).err(),
                Some(BuildError::InvalidValue {
                    column,
                    code: FieldCode::InvalidId
                })
            );
        }
        assert!(links.attach_by_keys(id(1), id(1)).is_ok());
        Ok(())
    }

    #[test]
    fn through_rejects_a_path_back_over_the_same_column() -> Result<(), BuildError> {
        let bad = Parent::links()?.through(Link::parent()?);
        let duplicate = Some(BuildError::DuplicateColumn);
        assert_eq!(bad.link_key().err(), duplicate);
        assert_eq!(bad.attach_by_keys(id(1), id(2)).err(), duplicate);
        assert_eq!(bad.update_link_by_keys(id(1), id(2)).err(), duplicate);
        assert_eq!(bad.detach_by_keys(id(1), id(2)).err(), duplicate);
        Ok(())
    }
}

#[test]
fn newer_version_advances_with_selected_fields_on_full_and_partial_indexes(
) -> Result<(), BuildError> {
    use super::{Conflict, Insert};
    let row = |key, partial| {
        let mut policy = Conflict::on(Child::id()?).replace(Child::title()?)?;
        if partial {
            policy = policy.where_null(Child::memo()?)?;
        }
        Child::insert()?
            .set(Child::id()?, &Id::new(key).unwrap())?
            .set(Child::title()?, &Text::parse(b"new", 24).unwrap())?
            .set(Child::version()?, &Id::new(3).unwrap())?
            .on_conflict(policy.if_newer(Child::version()?)?)
    };
    let single = row(1, false)?.statement()?;
    assert!(single.sql().contains(r#"ON CONFLICT ("id") DO UPDATE SET "title" = EXCLUDED."title", "version" = EXCLUDED."version" WHERE EXCLUDED."version" > pack_target."version" RETURNING"#));
    assert_eq!(single.bindings().len(), 3);
    let batch = Insert::batch_returning(vec![row(1, true)?, row(2, true)?])?;
    assert_eq!(batch[0].bindings().len(), 6);
    assert!(batch[0].sql().contains(r#"WHERE pack_target."memo" IS NULL AND EXCLUDED."memo" IS NULL AND EXCLUDED."version" > pack_target."version" RETURNING"#));
    assert_eq!(
        Insert::batch(vec![row(1, true)?, row(1, true)?]).err(),
        Some(BuildError::DuplicateConflictKey { row: 1 })
    );
    Ok(())
}

#[test]
fn guarded_updates_reject_ambiguous_or_unassigned_versions() -> Result<(), BuildError> {
    use super::Conflict;
    let version = Child::version()?;
    let policy = || Conflict::on(Child::id().unwrap());
    assert_eq!(
        policy().if_newer(Child::id()?).err(),
        Some(BuildError::ProtectedColumn)
    );
    assert_eq!(
        policy().if_newer(version)?.and(version).err(),
        Some(BuildError::ProtectedColumn)
    );
    assert_eq!(
        policy().if_newer(version)?.where_not_null(version).err(),
        Some(BuildError::ProtectedColumn)
    );
    assert_eq!(
        policy().where_null(version)?.if_newer(version).err(),
        Some(BuildError::ProtectedColumn)
    );
    assert_eq!(
        policy().if_newer(version)?.if_newer(Child::parent()?).err(),
        Some(BuildError::DuplicatePredicate)
    );
    assert_eq!(
        policy().replace(version)?.if_newer(version).err(),
        Some(BuildError::DuplicateColumn)
    );
    assert_eq!(
        policy().if_newer(version.nullable()).err(),
        Some(BuildError::NullKey)
    );
    let missing = Child::insert()?
        .set(Child::id()?, &Id::new(2).unwrap())?
        .on_conflict(policy().if_newer(version)?)?;
    assert_eq!(
        missing.statement().err(),
        Some(BuildError::MissingAssignment { column: "version" })
    );
    Ok(())
}

#[test]
fn version_checks_cover_every_row_and_manual_alias() -> Result<(), BuildError> {
    use super::{Conflict, Insert};
    let version = Child::version()?;
    let input = |n| Child::insert()?.set(Child::id()?, &Id::new(n).unwrap());
    let guard = Conflict::on(Child::id()?).if_newer(version)?;
    let valid = || {
        input(1)?
            .set(version, &Id::new(1).unwrap())?
            .on_conflict(Conflict::on(Child::id()?).if_newer(version)?)
    };
    let null = || {
        input(2)?
            .set_null(version.nullable())?
            .on_conflict(Conflict::on(Child::id()?).if_newer(version)?)
    };
    assert_eq!(null()?.statement().err(), Some(BuildError::NullKey));
    assert_eq!(
        Insert::batch(vec![valid()?, null()?]).err(),
        Some(BuildError::NullKey)
    );
    let bad = input(2)?
        .set(Column::<Child, i64>::new("version")?, &-1)?
        .on_conflict(guard)?;
    assert_eq!(
        Insert::batch(vec![valid()?, bad]).err(),
        Some(BuildError::InvalidValue {
            column: "version",
            code: FieldCode::InvalidId
        })
    );
    let unguarded = input(2)?
        .set(version, &Id::new(2).unwrap())?
        .on_conflict(Conflict::on(Child::id()?).replace(version)?)?;
    assert_eq!(
        Insert::batch(vec![valid()?, unguarded]).err(),
        Some(BuildError::InconsistentBatch { row: 1 })
    );
    Ok(())
}

mod ownership {
    use super::*;
    use crate::{Conflict, FieldWrite, Insert, Model, Table};

    model! {
        struct Shipment("shipments") {
            #[generated]
            key: Id => "shipment_id",
            #[insert_only]
            source: Id => "source_id",
            #[validate(crate::validate::inclusion(&["air", "sea"]))]
            #[insert_only]
            route: Option<Text>(3),
            units: i64,
            #[generated]
            received: Option<Id>,
        }
    }

    #[test]
    fn model_policy_checks_physical_columns_in_all_builders() -> Result<(), BuildError> {
        let id = Id::new(1).unwrap();
        let generated = BuildError::ReadOnly {
            column: "shipment_id",
        };
        let immutable = BuildError::ReadOnly {
            column: "source_id",
        };
        assert_eq!(Shipment::field_write("shipment_id"), FieldWrite::Generated);
        assert_eq!(Shipment::field_write("source_id"), FieldWrite::InsertOnly);
        assert_eq!(Shipment::field_write("units"), FieldWrite::Writable);
        let hand = Table::new("public", "shipments", Shipment::COLUMNS)?;
        assert_eq!(
            Insert::<Shipment>::new(hand)
                .set(Column::new("shipment_id")?, &id)
                .err(),
            Some(generated)
        );
        assert_eq!(
            Shipment::insert()?
                .set_from(Shipment::key()?, Parent::table()?, Parent::key()?, &id)
                .err(),
            Some(generated)
        );
        assert_eq!(
            Shipment::insert()?.set_null(Shipment::received()?).err(),
            Some(BuildError::ReadOnly { column: "received" })
        );
        let update = || Shipment::update(Shipment::key()?, &id);
        assert_eq!(
            update()?.set(Shipment::source()?, &id).err(),
            Some(immutable)
        );
        assert_eq!(
            update()?.set_null(Shipment::route()?).err(),
            Some(BuildError::ReadOnly { column: "route" })
        );
        assert_eq!(
            update()?.optimistic_lock(Shipment::source()?, id).err(),
            Some(immutable)
        );
        let key = Conflict::on(Shipment::units()?);
        assert_eq!(key.if_newer(Shipment::source()?).err(), Some(immutable));
        assert_eq!(
            Conflict::on(Shipment::units()?)
                .replace(Shipment::key()?)
                .err(),
            Some(generated)
        );
        let delete = Shipment::delete(Shipment::key()?, &id)?
            .optimistic_lock(Shipment::source()?, id)?
            .statement()?;
        assert!(delete
            .sql()
            .contains(r#"WHERE "shipment_id" = $1 AND "source_id" = $2"#));
        let record = Shipment {
            key: id,
            source: id,
            route: None,
            units: 0,
            received: None,
        };
        let edit = || record.edit(Shipment::key()?);
        assert_eq!(edit()?.set(Shipment::source()?, &id).err(), Some(immutable));
        assert_eq!(
            edit()?.set_null(Shipment::received()?).err(),
            Some(BuildError::ReadOnly { column: "received" })
        );
        assert_eq!(
            edit()?.optimistic_lock(Shipment::source()?).err(),
            Some(immutable)
        );
        Ok(())
    }

    #[test]
    fn default_values_are_explicit_and_never_drop_assignments() -> Result<(), BuildError> {
        let defaults = || Shipment::insert()?.default_values();
        let row = || Shipment::insert()?.set(Shipment::units()?, &3);
        assert_eq!(
            row()?.default_values().err(),
            Some(BuildError::MixedDefaults)
        );
        assert_eq!(
            defaults()?.set(Shipment::units()?, &3).err(),
            Some(BuildError::MixedDefaults)
        );
        assert_eq!(
            defaults()?.set_null(Shipment::route()?).err(),
            Some(BuildError::MixedDefaults)
        );
        assert_eq!(
            Insert::batch(vec![defaults()?, row()?]).err(),
            Some(BuildError::InconsistentBatch { row: 1 })
        );
        assert_eq!(
            Insert::batch(vec![defaults()?, Shipment::insert()?]).err(),
            Some(BuildError::InconsistentBatch { row: 1 })
        );
        let insert = defaults()?
            .on_conflict_do_nothing(Shipment::key()?)?
            .statement()?;
        assert!(insert
            .sql()
            .contains(r#"DEFAULT VALUES ON CONFLICT ("shipment_id") DO NOTHING RETURNING"#));
        assert!(insert.bindings().is_empty());
        let batch = Insert::batch_returning(vec![defaults()?, defaults()?])?;
        assert_eq!(batch.len(), 2);
        for statement in batch {
            assert_eq!(
                statement.sql(),
                r#"INSERT INTO "public"."shipments" DEFAULT VALUES RETURNING "shipment_id", "source_id", "route", "units", "received""#
            );
            assert!(statement.bindings().is_empty());
        }
        Ok(())
    }

    #[test]
    fn bulk_returns_database_values_and_preserves_validators() -> Result<(), BuildError> {
        let id = Id::new(9).unwrap();
        let bad = Text::parse(b"car", 3).unwrap();
        assert!(matches!(
            Shipment::insert()?.set(Shipment::route()?, &bad),
            Err(BuildError::InvalidValue {
                column: "route",
                ..
            })
        ));
        let row = Shipment::insert()?
            .set(Shipment::source()?, &id)?
            .set_null(Shipment::route()?)?
            .set(Shipment::units()?, &7)?
            .on_conflict(Conflict::on(Shipment::source()?).replace(Shipment::units()?)?)?;
        let sql = Insert::batch_returning(vec![row])?.remove(0);
        assert!(sql
            .sql()
            .contains(r#"("source_id", "route", "units") VALUES"#));
        assert!(sql
            .sql()
            .ends_with(r#"RETURNING "shipment_id", "source_id", "route", "units", "received""#));
        assert!(Shipment::from_row(&[
            Some(b"1".to_vec()),
            Some(b"9".to_vec()),
            Some(b"car".to_vec()),
            Some(b"7".to_vec()),
            None
        ])
        .is_err());
        Ok(())
    }
}

mod timestamps {
    use super::*;
    use crate::{Conflict, Timestamp};

    model! {
        struct Bin("bins") {
            id: Id,
            code: Option<Text>(8),
            version: Id,
            #[generated] created: Timestamp => "inserted_at",
            #[updated_at] updated: Timestamp => "changed_at",
        }
    }

    #[test]
    fn reset_only_write_touches_clock_without_reading_the_default() -> Result<(), BuildError> {
        let id = Id::new(1).unwrap();
        let update = || Bin::update(Bin::id()?, &id);
        assert_eq!(
            update()?.set_default(Bin::updated()?).err(),
            Some(BuildError::ReadOnly {
                column: "changed_at"
            })
        );
        let reset = update()?.set_default(Bin::code()?)?.bulk_statement()?;
        assert_eq!(
            reset.sql(),
            r#"UPDATE "public"."bins" SET "code" = DEFAULT, "changed_at" = statement_timestamp() WHERE "id" = $1"#
        );
        assert_eq!(reset.bindings(), [Some(b"1".to_vec())]);
        Ok(())
    }

    #[test]
    fn automatic_updates_use_mapped_columns_and_no_extra_bindings() -> Result<(), BuildError> {
        let id = Id::new(1).unwrap();
        let time = Bin::created()?.cast(b"2024-02-29T23:59:59Z").unwrap();
        let change = || Bin::update(Bin::id()?, &id);
        assert_eq!(
            change()?.set(Bin::updated()?, &time).err(),
            Some(BuildError::ReadOnly {
                column: "changed_at"
            })
        );
        assert_eq!(
            Bin::insert()?.set(Bin::created()?, &time).err(),
            Some(BuildError::ReadOnly {
                column: "inserted_at"
            })
        );
        let plain = change()?.set_null(Bin::code()?)?.bulk_statement()?;
        assert_eq!(plain.bindings(), &[None, Some(b"1".to_vec())]);
        assert!(plain.sql().contains(r#""changed_at" = CASE WHEN "code" IS DISTINCT FROM $1 THEN statement_timestamp() ELSE "changed_at" END"#));
        let locked = change()?
            .optimistic_lock(Bin::version()?, id)?
            .set_null(Bin::code()?)?
            .statement()?;
        assert!(locked.sql().contains(
            r#""changed_at" = statement_timestamp() WHERE "id" = $2 AND "version" = $3"#
        ));
        let insert = Bin::insert()?
            .set(Bin::id()?, &id)?
            .set_null(Bin::code()?)?
            .set(Bin::version()?, &id)?;
        let policy = Conflict::on(Bin::id()?)
            .replace(Bin::code()?)?
            .if_newer(Bin::version()?)?;
        let stmt = insert.on_conflict(policy)?.statement()?;
        assert!(stmt.sql().contains(r#"pack_target."code" IS DISTINCT FROM EXCLUDED."code" OR pack_target."version" IS DISTINCT FROM EXCLUDED."version""#));
        assert!(stmt.sql().contains(
            r#"ELSE pack_target."changed_at" END WHERE EXCLUDED."version" > pack_target."version""#
        ));
        assert_eq!(stmt.bindings().len(), 3);
        let skipped = Bin::insert()?
            .set(Bin::id()?, &id)?
            .on_conflict_do_nothing(Bin::id()?)?
            .statement()?;
        assert!(!skipped.sql().contains("statement_timestamp()"));
        Ok(())
    }

    #[test]
    fn upsert_batches_cannot_mix_clock_projections() -> Result<(), BuildError> {
        let key = Id::new(1).unwrap();
        let build = |row: crate::Insert<Bin>, id| {
            row.set(Bin::id()?, &id)?
                .set_null(Bin::code()?)?
                .on_conflict(Conflict::on(Bin::id()?).replace(Bin::code()?)?)
        };
        let partial = crate::Table::new("public", "bins", &["id", "code"])?;
        let rows = vec![
            build(Bin::insert()?, key)?,
            build(crate::Insert::new(partial), Id::new(2).unwrap())?,
        ];
        assert_eq!(
            crate::Insert::batch(rows).err(),
            Some(BuildError::InconsistentBatch { row: 1 })
        );
        Ok(())
    }

    #[test]
    fn two_update_clocks_are_ambiguous() {
        model! { struct Ambiguous("bins") {
            #[updated_at] first: Timestamp,
            #[updated_at] second: Timestamp,
        } }
        assert_eq!(
            Ambiguous::table().err(),
            Some(BuildError::DuplicateTimestamp)
        );
    }
}

mod record_keys {
    use super::*;
    use crate::Uuid;

    model! {
        struct Issue("issues") {
            team: Id => "team_id", number: Id, slug: Uuid, parent: Option<Id>, title: Text(24),
        }
        keys {
            primary(team, number);
            public_key(team, slug: Uuid);
            by_slug(slug: Uuid);
            invalid(team, parent);
            repeated(team, team);
            scoped(team, slug: Uuid, number);
            duplicate_tail(team, number, team);
            nullable_tail(team, number, parent);
        }
    }

    model! {
        struct Comment("comments") {
            org: Id, issue: Uuid, number: Id,
        }
        keys {
            identity(org, issue: Uuid, number);
            reversed(number, issue: Uuid, org);
        }
    }
    associations! {
        has_many Issue::comments(team, slug: Uuid) => Comment::owner(org, issue);
    }

    #[test]
    fn composite_link_protects_both_assignments_and_conflict_scope() -> Result<(), BuildError> {
        let issue = Issue {
            team: Id::new(1).unwrap(),
            number: Id::new(7).unwrap(),
            slug: Uuid::from_bytes([3; 16]),
            parent: None,
            title: Text::parse(b"Discussion", 24).unwrap(),
        };
        let link = Issue::comments()?;
        let identity = Comment::identity()?;
        let insert = link.insert_with_key(&issue, &identity, issue.number)?;
        assert_eq!(insert.statement()?.bindings().len(), 3);
        assert!(matches!(
            link.insert_with_key(&issue, &Comment::reversed()?, issue.number),
            Err(BuildError::ProtectedColumn)
        ));
        assert!(matches!(
            link.insert(&issue)?.set(Comment::org()?, &issue.number),
            Err(BuildError::ProtectedColumn)
        ));
        assert!(matches!(
            link.insert(&issue)?.on_conflict_do_nothing(Comment::org()?),
            Err(BuildError::ProtectedColumn)
        ));
        let edit =
            || link.update_by_key((issue.team, issue.slug), Comment::number()?, &issue.number);
        assert!(matches!(
            edit()?.set(Comment::number()?, &issue.team),
            Err(BuildError::ProtectedColumn)
        ));
        assert!(matches!(
            edit()?.set_default(Comment::number()?),
            Err(BuildError::ProtectedColumn)
        ));
        assert!(matches!(
            edit()?.set(Comment::issue()?, &issue.slug),
            Err(BuildError::ProtectedColumn)
        ));
        let comment = Comment {
            org: issue.team,
            issue: issue.slug,
            number: issue.number,
        };
        assert_eq!(
            Comment::owner()?.select(&comment)?.bind_values(),
            Issue::public_key()?
                .select((issue.team, issue.slug))?
                .bind_values()
        );
        Ok(())
    }

    #[test]
    fn wider_keys_bind_all_fields_and_keep_the_entire_conflict_scope() -> Result<(), BuildError> {
        let key = Issue::scoped()?;
        let point = (
            Id::new(4).unwrap(),
            Uuid::from_bytes([2; 16]),
            Id::new(9).unwrap(),
        );
        let expected = [
            b"4".to_vec(),
            point.1.to_string().into_bytes(),
            b"9".to_vec(),
        ];
        assert_eq!(key.select(point)?.bind_values()[..3], expected);
        let insert = key.insert(point)?.statement()?;
        assert_eq!(insert.bindings(), expected.map(Some));
        let upsert = key
            .insert(point)?
            .on_conflict(key.conflict()?)?
            .statement()?;
        assert!(upsert
            .sql()
            .contains(r#"ON CONFLICT ("team_id", "slug", "number") DO NOTHING"#));
        let incomplete = crate::Conflict::on(Issue::team()?).and(Issue::slug()?)?;
        assert!(matches!(
            key.insert(point)?.on_conflict(incomplete),
            Err(BuildError::ProtectedColumn)
        ));
        assert!(matches!(
            key.update(point)?.set(Issue::number()?, &point.0),
            Err(BuildError::ProtectedColumn)
        ));
        assert!(matches!(
            Issue::duplicate_tail(),
            Err(BuildError::DuplicateColumn)
        ));
        assert!(matches!(Issue::nullable_tail(), Err(BuildError::NullKey)));
        Ok(())
    }

    #[test]
    fn eight_key_components_are_never_truncated() -> Result<(), BuildError> {
        model! {
            struct Cell("cells") {
                a: Id, b: Id, c: Id, d: Id, e: Id, f: Id, g: Id, h: Id, body: Text(8),
            }
            keys { identity(a, b, c, d, e, f, g, h); }
        }
        let key = Cell::identity()?;
        let id = |n| Id::new(n).unwrap();
        let point = (id(1), id(2), id(3), id(4), id(5), id(6), id(7), id(8));
        let title = Text::parse(b"changed", 8).unwrap();
        let change = key.update(point)?.set(Cell::body()?, &title)?.statement()?;
        assert!(change.sql().contains(r#"AND "h" = $9"#));
        assert_eq!(change.bindings()[8].as_deref(), Some(b"8".as_slice()));
        assert!(matches!(
            key.update(point)?.set(Cell::h()?, &id(1)),
            Err(BuildError::ProtectedColumn)
        ));
        assert_eq!(key.delete(point)?.statement()?.bindings().len(), 8);
        Ok(())
    }

    #[test]
    fn record_key_reads_and_protects_every_component() -> Result<(), BuildError> {
        let row = Issue {
            team: Id::new(4).unwrap(),
            number: Id::new(9).unwrap(),
            slug: Uuid::from_bytes([2; 16]),
            parent: None,
            title: Text::parse(b"Before", 24).unwrap(),
        };
        let key = Issue::primary()?;
        let point = key.value(&row)?;
        assert_eq!(point, (row.team, row.number));
        let q = key.select(point)?;
        assert_eq!(
            q.bind_values(),
            [b"4".to_vec(), b"9".to_vec(), b"2".to_vec()]
        );
        let public = Issue::public_key()?.select((row.team, row.slug))?;
        assert_eq!(public.bind_values()[1], row.slug.to_string().into_bytes());
        assert_eq!(Issue::by_slug()?.value(&row)?, row.slug);
        for column in [Issue::team()?, Issue::number()?] {
            assert!(matches!(
                key.update(point)?.set(column, &row.team),
                Err(BuildError::ProtectedColumn)
            ));
        }
        let change = key
            .update(point)?
            .set(Issue::title()?, &row.title)?
            .statement()?;
        assert!(
            change
                .sql()
                .contains(r#"WHERE "team_id" = $2 AND "number" = $3"#),
            "{}",
            change.sql()
        );
        let delete = key.delete(point)?.statement()?;
        assert!(delete
            .sql()
            .contains(r#"WHERE "team_id" = $1 AND "number" = $2"#));
        assert!(matches!(Issue::invalid(), Err(BuildError::NullKey)));
        assert!(matches!(
            Issue::repeated(),
            Err(BuildError::DuplicateColumn)
        ));
        Ok(())
    }
}
