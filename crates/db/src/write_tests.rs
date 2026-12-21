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

associations! {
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
