use super::*;
use schema::{Change, IndexKey, IndexPredicate, Kind, SchemaError};

#[test]
fn expression_index_keeps_key_order_and_predicate() {
    let table = schema::Table::new("bids")
        .add("supplier_id", Kind::Identity)
        .add("sku", schema::Text::new())
        .add("retired", Kind::Boolean(None));
    let index = Change::ExpressionIndex {
        name: "active_bid",
        table: "bids",
        unique: true,
        keys: &[IndexKey::Column("supplier_id"), IndexKey::Lower("sku")],
        predicate: Some(IndexPredicate::IsNull("retired")),
    };
    let migration = Migration::schema(
        1,
        "bids",
        PostgresSchema,
        &[Change::CreateTable(table), index],
    )
    .unwrap();
    assert!(migration.sql().contains(r#"CREATE UNIQUE INDEX active_bid ON public.bids (supplier_id, lower(sku COLLATE "C")) WHERE retired IS NULL;"#));
}

#[test]
fn expression_index_rejects_bad_names_types_and_repeated_columns() {
    fn rejected(keys: &'static [IndexKey]) -> SchemaError {
        let table = schema::Table::new("bids")
            .add("id", Kind::Identity)
            .add("sku", schema::Text::new());
        let change = Change::ExpressionIndex {
            name: "bid_key",
            table: "bids",
            unique: true,
            keys,
            predicate: None,
        };
        Migration::schema(
            1,
            "bids",
            PostgresSchema,
            &[Change::CreateTable(table), change],
        )
        .err()
        .unwrap()
    }
    assert_eq!(
        rejected(&[IndexKey::Lower("id")]),
        SchemaError::InvalidColumn("id")
    );
    assert_eq!(
        rejected(&[IndexKey::Lower("unknown")]),
        SchemaError::InvalidKey("bids")
    );
    assert_eq!(
        rejected(&[IndexKey::Column("sku"), IndexKey::Lower("sku")]),
        SchemaError::Duplicate("sku")
    );
    assert!(matches!(
        rejected(&[IndexKey::Lower("sku()")]),
        SchemaError::InvalidIdentifier(_)
    ));
}

model! {
    struct Bid("bids") {
        #[insert_only]
        supplier: Id => "supplier_id",
        code: Text(16) => "sku",
        amount: i64,
        version: Id,
        retired: Option<Id>,
        label: Option<Text>(12),
    }
}

fn key() -> Result<Conflict<Bid>, BuildError> {
    Conflict::on(Bid::supplier()?)
        .and_lower(Bid::code()?)?
        .where_null(Bid::retired()?)
}

fn bid(supplier: i64, code: &str, amount: i64) -> Result<Insert<Bid>, BuildError> {
    Bid::insert()?
        .set(Bid::supplier()?, &Id::new(supplier).unwrap())?
        .set(Bid::code()?, &Text::parse(code.as_bytes(), 16).unwrap())?
        .set(Bid::amount()?, &amount)?
        .set(Bid::version()?, &Id::new(3).unwrap())?
        .set_null(Bid::retired()?)
}

#[test]
fn expression_target_is_separate_from_update_conditions() -> Result<(), BuildError> {
    let policy = key()?
        .if_newer(Bid::version()?)?
        .replace_if_lower(Bid::amount()?)?;
    let stmt = bid(1, "O'RING", 90)?.on_conflict(policy)?.statement()?;
    assert!(stmt.sql().contains(r#"ON CONFLICT ("supplier_id", lower("sku" COLLATE "C")) WHERE "retired" IS NULL DO UPDATE SET"#));
    assert!(stmt.sql().contains(r#"WHERE pack_target."retired" IS NULL AND EXCLUDED."retired" IS NULL AND EXCLUDED."version" > pack_target."version" AND EXCLUDED."amount" < pack_target."amount""#));
    assert!(!stmt.sql().contains("O'RING"));
    Ok(())
}

#[test]
fn conditions_protect_keys_and_require_replacements() -> Result<(), BuildError> {
    assert_eq!(
        key()?.and(Bid::code()?).err(),
        Some(BuildError::DuplicateColumn)
    );
    assert_eq!(
        key()?.replace_if_changed(Bid::code()?).err(),
        Some(BuildError::ProtectedColumn)
    );
    assert_eq!(
        key()?.replace_if_higher(Bid::retired()?).err(),
        Some(BuildError::ProtectedColumn)
    );
    assert_eq!(
        key()?
            .replace_if_lower(Bid::amount()?)?
            .replace_if_higher(Bid::amount()?)
            .err(),
        Some(BuildError::DuplicateColumn)
    );
    let missing = bid(1, "x", 1)?.on_conflict(key()?.replace_if_changed(Bid::label()?)?)?;
    assert_eq!(
        missing.statement().err(),
        Some(BuildError::MissingAssignment { column: "label" })
    );
    let sql = bid(1, "x", 1)?
        .set_null(Bid::label()?)?
        .on_conflict(
            Conflict::on_lower(Bid::code()?)
                .replace_if_changed(Bid::label()?)?
                .replace_if_higher(Bid::amount()?)?,
        )?
        .statement()?;
    assert!(sql.sql().contains(r#"WHERE EXCLUDED."label" IS DISTINCT FROM pack_target."label" AND EXCLUDED."amount" > pack_target."amount""#));
    Ok(())
}

#[test]
fn batch_compares_only_folded_keys_and_requires_identical_policies() -> Result<(), BuildError> {
    let row = |supplier, code: &str| {
        bid(supplier, code, 10)?.on_conflict(key()?.replace_if_lower(Bid::amount()?)?)
    };
    let other = bid(2, "y", 10)?.on_conflict(key()?.replace_if_higher(Bid::amount()?)?)?;
    assert_eq!(
        Insert::batch(vec![row(1, "x")?, other]).err(),
        Some(BuildError::InconsistentBatch { row: 1 })
    );
    let plain = bid(1, "x", 10)?.on_conflict(
        Conflict::on(Bid::supplier()?)
            .and(Bid::code()?)?
            .where_null(Bid::retired()?)?
            .replace_if_lower(Bid::amount()?)?,
    )?;
    assert_eq!(
        Insert::batch(vec![row(1, "x")?, plain]).err(),
        Some(BuildError::InconsistentBatch { row: 1 })
    );
    assert_eq!(
        Insert::batch(vec![row(1, "X")?, row(2, "x")?, row(1, "y")?, row(1, "x")?]).err(),
        Some(BuildError::DuplicateConflictKey { row: 3 })
    );
    Ok(())
}

#[test]
fn manually_encoded_keys_still_require_valid_text_on_every_row() -> Result<(), BuildError> {
    struct Raw;
    impl BindValue for Raw {
        fn to_bind_bytes(&self) -> Vec<u8> {
            vec![0xff]
        }
    }
    let row = || {
        Bid::insert()?
            .set(Column::<Bid, Raw>::new("sku")?, &Raw)?
            .set(Bid::amount()?, &1)
    };
    let policy = || Conflict::on_lower(Bid::code()?).replace_if_lower(Bid::amount()?);
    let error = BuildError::InvalidValue {
        column: "sku",
        code: FieldCode::InvalidText,
    };
    assert_eq!(
        row()?
            .on_conflict(Conflict::on_lower(Bid::code()?))?
            .statement()
            .err(),
        Some(error)
    );
    let valid = Bid::insert()?
        .set(Bid::code()?, &Text::parse(b"ok", 16).unwrap())?
        .set(Bid::amount()?, &1)?
        .on_conflict(policy()?)?;
    assert_eq!(
        Insert::batch(vec![valid, row()?.on_conflict(policy()?)?]).err(),
        Some(error)
    );
    Ok(())
}

#[test]
fn nullable_keys_remain_distinct_and_plain_keys_keep_their_case() -> Result<(), BuildError> {
    let row = |code: &str| {
        let policy = Conflict::on(Bid::code()?)
            .and_lower(Bid::label()?)?
            .replace_if_lower(Bid::amount()?)?;
        bid(1, code, 5)?
            .set_null(Bid::label()?)?
            .on_conflict(policy)
    };
    Insert::batch(vec![row("x")?, row("x")?])?;
    let plain = |code: &str| {
        bid(1, code, 5)?.on_conflict(Conflict::on(Bid::code()?).replace_if_lower(Bid::amount()?)?)
    };
    Insert::batch(vec![plain("x")?, plain("X")?])?;
    Ok(())
}
