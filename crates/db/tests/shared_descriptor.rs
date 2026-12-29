use pack_db::{model, BuildError, Dialect, FetchError, Id, Order, PageLimit, ReadQuery, WriteKind};

model! {
    pub struct Item("items") {
        pub id: Id,
        pub value: Id,
    }
}

#[test]
fn plain_writes_preserve_assignments_and_scope_without_dropping_guards() -> Result<(), BuildError> {
    let id = Id::new(7).unwrap();
    let value = Id::new(11).unwrap();
    let insert = Item::insert()?.set(Item::value()?, &value)?.statement()?;
    let descriptor = insert.descriptor().unwrap();
    assert_eq!(descriptor.kind, WriteKind::Insert);
    assert_eq!((descriptor.schema, descriptor.table), ("public", "items"));
    assert_eq!(descriptor.columns, &["id", "value"]);
    assert_eq!(descriptor.assignments, [("value", Some(b"11".to_vec()))]);
    assert!(descriptor.equalities.is_empty());

    let update = Item::update(Item::id()?, &id)?
        .set(Item::value()?, &value)?
        .statement()?;
    let change = update.descriptor().unwrap();
    assert_eq!(change.kind, WriteKind::Update);
    assert_eq!(change.assignments, descriptor.assignments);
    assert_eq!(change.equalities, [("id", b"7".to_vec())]);

    let delete = Item::delete(Item::id()?, &id)?.statement()?;
    let removal = delete.descriptor().unwrap();
    assert_eq!(removal.kind, WriteKind::Delete);
    assert_eq!(removal.equalities, change.equalities);
    assert!(removal.assignments.is_empty());

    let guarded = Item::delete(Item::id()?, &id)?.guard(Item::value()?, &value)?;
    assert!(guarded.statement()?.descriptor().is_none());
    assert!(Item::insert()?
        .default_values()?
        .statement()?
        .descriptor()
        .is_none());
    Ok(())
}

#[test]
fn bounded_reads_bind_the_limit_and_reject_unsupported_mysql_scopes_before_io() {
    let select = || Item::select(PageLimit::new(3).unwrap()).unwrap();
    for (dialect, expected) in [
        (
            Dialect::Postgres,
            r#"SELECT "id", "value" FROM "public"."items" LIMIT $1"#,
        ),
        (
            Dialect::Sqlite,
            r#"SELECT "id", "value" FROM "public"."items" LIMIT ?1"#,
        ),
        (
            Dialect::Mysql,
            "SELECT `id`, `value` FROM `public`.`items` LIMIT ?",
        ),
    ] {
        let rows = select()
            .run(dialect, |sql, params, cap| {
                assert_eq!(sql, expected);
                assert_eq!(params, [b"3"]);
                assert_eq!(cap, 3);
                Ok::<_, ()>(vec![vec![Some(b"7".to_vec()), Some(b"11".to_vec())]])
            })
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, Id::new(7).unwrap());
        assert_eq!(rows[0].value, Id::new(11).unwrap());
    }
    let mut supported = select();
    supported
        .eq(&Item::id().unwrap(), &Id::new(7).unwrap())
        .unwrap();
    supported
        .order_by(&Item::value().unwrap(), Order::Desc)
        .unwrap();
    supported
        .order_by(&Item::id().unwrap(), Order::Asc)
        .unwrap();
    let rows = supported.run(Dialect::Mysql, |sql, params, cap| {
        assert_eq!(sql, "SELECT `id`, `value` FROM `public`.`items` WHERE `id` = ? ORDER BY `value` DESC, `id` ASC LIMIT ?");
        assert_eq!(params, [b"7", b"3"]);
        assert_eq!(cap, 3);
        Ok::<_, ()>(vec![vec![Some(b"7".to_vec()), Some(b"11".to_vec())]])
    }).unwrap();
    assert_eq!(rows[0].id, Id::new(7).unwrap());
    assert_eq!(rows[0].value, Id::new(11).unwrap());

    let mut nullable_order = select();
    nullable_order
        .order_by(&Item::id().unwrap(), Order::AscNullsFirst)
        .unwrap();
    let mut membership = select();
    membership
        .filter(
            Item::id()
                .unwrap()
                .is_in(&[Id::new(7).unwrap(), Id::new(9).unwrap()])
                .unwrap(),
        )
        .unwrap();
    for query in [nullable_order, membership] {
        assert!(matches!(
            query.run::<(), _>(Dialect::Mysql, |_, _, _| panic!("unexpected I/O")),
            Err(FetchError::Build(BuildError::UnsupportedDialect))
        ));
    }
}

model! { pub struct Identity("identity") { #[generated] pub id: Id, pub value: Id } }
model! { pub struct LockIdentity("lock_identity") { #[lock_version] pub id: Id, pub value: Id } }
#[test]
fn generated_identity_requires_declared_id_and_excludes_lock() -> Result<(), BuildError> {
    let value = Id::new(7).unwrap();
    assert!(
        Identity::insert()?
            .set(Identity::value()?, &value)?
            .statement()?
            .descriptor()
            .unwrap()
            .generated_id
    );
    assert!(
        !Item::insert()?
            .set(Item::value()?, &value)?
            .statement()?
            .descriptor()
            .unwrap()
            .generated_id
    );
    assert!(
        !LockIdentity::insert()?
            .set(LockIdentity::value()?, &value)?
            .statement()?
            .descriptor()
            .unwrap()
            .generated_id
    );
    Ok(())
}

#[test]
fn binary_transport_is_explicit_and_legacy_text_is_unchanged() {
    use pack_db::{Binary, BindValue, Param, TextEncoding, TransportError, TransportValue};
    struct CustomText;
    impl BindValue for CustomText {
        fn to_bind_bytes(&self) -> Vec<u8> {
            br"\x00ff".to_vec()
        }
    }
    let raw = Binary::new(&[0, 255]).unwrap();
    assert_eq!(raw.to_bind_bytes(), br"\x00ff");
    assert_eq!(
        raw.to_transport_value(),
        TransportValue::Binary(Some(vec![0, 255]))
    );
    assert_eq!(
        Param::Binary(&raw).to_transport_value(),
        raw.to_transport_value()
    );
    assert_eq!(
        Param::Text(br"\x00ff").to_transport_value(),
        TransportValue::Text(Some(br"\x00ff".to_vec()))
    );
    assert_eq!(
        CustomText.to_transport_value(),
        TransportValue::Text(Some(br"\x00ff".to_vec()))
    );
    for raw in [vec![], vec![0, 255]] {
        let binary = Binary::new(&raw).unwrap();
        assert_eq!(
            binary
                .to_transport_value()
                .into_text(TextEncoding::PostgresBinaryHex),
            Ok(Some(binary.to_bind_bytes()))
        );
        assert_eq!(
            binary
                .to_transport_value()
                .into_text(TextEncoding::TextOnly),
            Err(TransportError::UnsupportedBinary)
        );
    }
    assert_eq!(
        TransportValue::Text(Some(vec![])).into_text(TextEncoding::TextOnly),
        Ok(Some(vec![]))
    );
    assert_eq!(
        TransportValue::Text(None).into_text(TextEncoding::TextOnly),
        Ok(None)
    );
    assert_eq!(
        TransportValue::Binary(None).into_text(TextEncoding::TextOnly),
        Err(TransportError::UnsupportedBinary)
    );
    assert_eq!(
        TransportValue::Binary(None).into_text(TextEncoding::PostgresBinaryHex),
        Ok(None)
    );
}
