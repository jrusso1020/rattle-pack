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
