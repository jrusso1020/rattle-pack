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

use pack_db::Binary;
model! { pub struct Blob("blobs") { pub id:Id, pub payload:Option<Binary>(8) } }

#[test]
fn binary_builder_and_nested_predicates_reject_before_io() -> Result<(), BuildError> {
    use pack_db::{
        BindValue, Param, Query, RawRows, Session, TransportKind, TransportValue, WriteError,
        WriteSession, WriteStatement,
    };
    struct Fake {
        dialect: Dialect,
        calls: usize,
    }
    impl Session for Fake {
        type Error = ();
        fn dialect(&self) -> Dialect {
            self.dialect
        }
        fn query(&mut self, _: &'static str, _: &[&[u8]], _: usize) -> Result<RawRows, ()> {
            self.calls += 1;
            Ok(vec![])
        }
        fn select(&mut self, _: &str, _: &[&[u8]], _: usize) -> Result<RawRows, ()> {
            self.calls += 1;
            Ok(vec![])
        }
        fn commit(self) -> Result<(), ()> {
            Ok(())
        }
        fn rollback(self) -> Result<(), ()> {
            Ok(())
        }
    }
    impl WriteSession for Fake {
        fn execute_write(&mut self, _: &WriteStatement) -> Result<RawRows, ()> {
            self.calls += 1;
            Ok(vec![])
        }
    }
    let id = Id::new(1).unwrap();
    for raw in [vec![], vec![0, 255]] {
        let value = Binary::new(&raw).unwrap();
        let statement = Blob::insert()?
            .set(Blob::id()?, &id)?
            .set(Blob::payload()?, &value)?
            .statement()?;
        let descriptor = statement.descriptor().unwrap();
        assert_eq!(
            descriptor.transport_assignments[1].1,
            TransportValue::Binary(Some(raw.clone()))
        );
        assert!(descriptor.result_formats.contains(&TransportKind::Binary));
        assert_eq!(statement.bindings()[1], Some(value.to_bind_bytes()));
        for dialect in [Dialect::Sqlite, Dialect::Mysql] {
            let mut tx = Fake { dialect, calls: 0 };
            assert!(matches!(
                tx.insert(
                    Blob::insert()?
                        .set(Blob::id()?, &id)?
                        .set(Blob::payload()?, &value)?
                ),
                Err(WriteError::Build(BuildError::UnsupportedDialect))
            ));
            assert!(matches!(
                tx.insert(
                    Blob::insert()?
                        .set(Blob::id()?, &id)?
                        .set_null(Blob::payload()?)?
                ),
                Err(WriteError::Build(BuildError::UnsupportedDialect))
            ));
            let mut inner = Blob::select(PageLimit::new(1).unwrap())?;
            inner.filter(
                Blob::payload()?
                    .eq(&value)
                    .and(Blob::payload()?.is_null().negate())?,
            )?;
            let mut outer = Item::select(PageLimit::new(1).unwrap())?;
            outer.filter(Item::id()?.in_query(inner, Blob::id()?)?)?;
            assert!(matches!(
                tx.all(outer),
                Err(FetchError::Build(BuildError::UnsupportedDialect))
            ));
            let params = [Param::Binary(&value)];
            assert!(matches!(
                tx.fetch(Query::<Item>::one(
                    "SELECT id,value FROM items WHERE value=$1",
                    &params
                )),
                Err(FetchError::Build(BuildError::UnsupportedDialect))
            ));
            assert_eq!(tx.calls, 0);
            let text = [Param::Text(br"\x00ff")];
            assert!(tx
                .fetch(Query::<Item>::one(
                    "SELECT id,value FROM items WHERE value=$1",
                    &text
                ))
                .is_ok());
            assert_eq!(tx.calls, 1);
        }
        let mut tx = Fake {
            dialect: Dialect::Postgres,
            calls: 0,
        };
        assert!(tx
            .insert(
                Blob::insert()?
                    .set(Blob::id()?, &id)?
                    .set(Blob::payload()?, &value)?
            )
            .is_ok());
        assert_eq!(tx.calls, 1);
    }
    let null = Blob::insert()?
        .set(Blob::id()?, &id)?
        .set_null(Blob::payload()?)?
        .statement()?;
    assert_eq!(
        null.descriptor().unwrap().transport_assignments[1].1,
        TransportValue::Binary(None)
    );
    Ok(())
}

#[test]
fn binary_join_and_preload_plans_preflight_before_parent_io() -> Result<(), BuildError> {
    fn relation() -> Result<pack_db::HasMany<Item, Blob>, BuildError> {
        Ok(pack_db::HasMany::new(
            |v: &Item| v.id,
            |v: &Blob| v.id,
            Item::id()?,
            Blob::id()?,
        ))
    }
    fn reject<Q: ReadQuery>(query: Q, dialect: Dialect) {
        let mut calls = 0;
        let result = query.run(dialect, |_, _, _| {
            calls += 1;
            Ok::<_, ()>(vec![])
        });
        assert!(matches!(
            result,
            Err(FetchError::Build(BuildError::UnsupportedDialect))
        ));
        assert_eq!(calls, 0);
    }
    for dialect in [Dialect::Sqlite, Dialect::Mysql] {
        reject(
            Item::select(PageLimit::new(1).unwrap())?.inner_join(relation()?)?,
            dialect,
        );
        reject(
            Item::select(PageLimit::new(1).unwrap())?
                .preload(relation()?, Blob::select(PageLimit::new(1).unwrap())?),
            dialect,
        );
        let mut outer = Item::select(PageLimit::new(1).unwrap())?;
        outer.filter(relation()?.exists_where(Blob::payload()?.is_null())?)?;
        reject(outer, dialect);
        let value = Binary::new(&[0, 255]).unwrap();
        let mut inner = Blob::select(PageLimit::new(1).unwrap())?;
        let condition = Blob::payload()?
            .is_in(std::slice::from_ref(&value))?
            .or(Blob::payload()?.is_null())?;
        assert_eq!(
            condition.transport_values(),
            &[pack_db::TransportValue::Binary(Some(vec![0, 255]))]
        );
        inner.filter(condition.clone().negate())?;
        let mut outer = Item::select(PageLimit::new(1).unwrap())?;
        outer.filter(Item::id()?.in_query(inner, Blob::id()?)?)?;
        reject(outer, dialect);
    }
    let query = Item::select(PageLimit::new(1).unwrap())?
        .inner_join(relation()?)?
        .select(Item::id()?, Blob::id()?)?;
    let mut calls = 0;
    assert!(query
        .run(Dialect::Sqlite, |_, _, _| {
            calls += 1;
            Ok::<_, ()>(vec![])
        })
        .is_ok());
    assert_eq!(calls, 1);
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct CopyBinary(u8);
impl pack_db::BindValue for CopyBinary {
    fn transport_kind() -> pack_db::TransportKind {
        pack_db::TransportKind::Binary
    }
    fn to_bind_bytes(&self) -> Vec<u8> {
        pack_db::BindValue::to_bind_bytes(&Binary::new(&[self.0]).unwrap())
    }
    fn to_transport_value(&self) -> pack_db::TransportValue {
        pack_db::TransportValue::Binary(Some(vec![self.0]))
    }
}
impl pack_db::CastValue for CopyBinary {
    fn cast_bytes(bytes: &[u8]) -> Result<Self, pack_db::FieldCode> {
        if bytes.len() == 1 {
            Ok(Self(bytes[0]))
        } else {
            Err(pack_db::FieldCode::InvalidValue)
        }
    }
    fn decode_bytes(bytes: &[u8]) -> Result<Self, pack_db::FieldCode> {
        let value = <Binary as pack_db::CastValue>::decode_bytes(bytes)?;
        Self::cast_bytes(value.as_bytes())
    }
}
impl pack_db::CustomField for CopyBinary {}
model! { struct BinaryCursor("binary_cursor") { id:Id, marker:CopyBinary } }
#[test]
fn typed_binary_cursor_keeps_provenance_and_rejects_before_io() -> Result<(), BuildError> {
    // Builtin Binary is not Copy; use the existing generic Copy+Ord cursor path.
    for dialect in [Dialect::Sqlite, Dialect::Mysql, Dialect::Postgres] {
        let query = BinaryCursor::select(PageLimit::new(1).unwrap())?.page_by(
            (BinaryCursor::marker()?, BinaryCursor::id()?),
            (Order::Asc, Order::Asc),
            Some((CopyBinary(255), Id::new(1).unwrap())),
        )?;
        assert!(query
            .transport_values()
            .iter()
            .any(|v| *v == pack_db::TransportValue::Binary(Some(vec![255]))));
        let mut calls = 0;
        let result = query.run(dialect, |_, _, _| {
            calls += 1;
            Ok::<_, ()>(vec![])
        });
        if dialect == Dialect::Postgres {
            assert!(result.is_ok());
            assert_eq!(calls, 1);
        } else {
            assert!(matches!(
                result,
                Err(FetchError::Build(BuildError::UnsupportedDialect))
            ));
            assert_eq!(calls, 0);
        }
    }
    Ok(())
}

model! { struct EditPair("edit_pairs") { id:Id, a:Id, b:Id } }
model! { struct WideClear("wide_clear") { id:Id,k1:Id,k2:Id,k3:Id,k4:Id,k5:Id,k6:Id,k7:Id,k8:Id,k9:Id,k10:Id,k11:Id,k12:Id,k13:Id,k14:Id,k15:Id,payload:Option<Binary>(8) } }
#[test]
fn edit_reset_and_static_null_keep_transport_metadata_in_sync() -> Result<(), BuildError> {
    use pack_db::{Edit, TransportValue};
    let original = EditPair {
        id: Id::new(1).unwrap(),
        a: Id::new(2).unwrap(),
        b: Id::new(3).unwrap(),
    };
    let edit = || Edit::new(&original, EditPair::table()?, EditPair::id()?);
    let changed = edit()?
        .set(EditPair::a()?, &Id::new(4).unwrap())?
        .set(EditPair::b()?, &Id::new(5).unwrap())?
        .set(EditPair::a()?, &Id::new(6).unwrap())?
        .into_update()
        .unwrap()
        .statement()?;
    assert_eq!(
        changed.descriptor().unwrap().transport_assignments,
        vec![
            ("b", TransportValue::Text(Some(b"5".to_vec()))),
            ("a", TransportValue::Text(Some(b"6".to_vec())))
        ]
    );
    assert_eq!(
        changed.bindings(),
        &[
            Some(b"5".to_vec()),
            Some(b"6".to_vec()),
            Some(b"1".to_vec())
        ]
    );
    let restored = edit()?
        .set(EditPair::a()?, &Id::new(4).unwrap())?
        .set(EditPair::b()?, &Id::new(5).unwrap())?
        .set(EditPair::a()?, &original.a)?
        .into_update()
        .unwrap()
        .statement()?;
    assert_eq!(
        restored.descriptor().unwrap().transport_assignments,
        vec![("b", TransportValue::Text(Some(b"5".to_vec())))]
    );
    assert!(edit()?
        .set(EditPair::a()?, &Id::new(4).unwrap())?
        .set(EditPair::a()?, &original.a)?
        .into_update()
        .is_none());
    let bound_null = Blob::update(Blob::id()?, &Id::new(1).unwrap())?
        .set_null(Blob::payload()?)?
        .bulk_statement()?;
    assert_eq!(
        bound_null.transport_inputs(),
        &[
            TransportValue::Binary(None),
            TransportValue::Text(Some(b"1".to_vec()))
        ]
    );
    let mut update = WideClear::update(WideClear::id()?, &Id::new(1).unwrap())?
        .set_null(WideClear::payload()?)?;
    for (index, column) in [
        WideClear::k1()?,
        WideClear::k2()?,
        WideClear::k3()?,
        WideClear::k4()?,
        WideClear::k5()?,
        WideClear::k6()?,
        WideClear::k7()?,
        WideClear::k8()?,
        WideClear::k9()?,
        WideClear::k10()?,
        WideClear::k11()?,
        WideClear::k12()?,
        WideClear::k13()?,
        WideClear::k14()?,
        WideClear::k15()?,
    ]
    .into_iter()
    .enumerate()
    {
        update = update.filter(column, &Id::new(index as i64 + 2).unwrap())?;
    }
    let clear = update.bulk_statement()?;
    assert_eq!(clear.transport_inputs().len(), 16);
    assert_eq!(clear.bindings().len(), 16);
    for (index, value) in clear.transport_inputs().iter().enumerate() {
        assert_eq!(
            *value,
            TransportValue::Text(Some((index + 1).to_string().into_bytes()))
        );
    }
    assert!(clear.sql().contains("\"payload\" = NULL"));
    assert!(!clear.supports_dialect(Dialect::Sqlite));
    assert!(!clear.supports_dialect(Dialect::Mysql));
    assert!(clear.supports_dialect(Dialect::Postgres));
    Ok(())
}

struct DecodeOnly;
impl pack_model::ReadField for DecodeOnly {
    type Limit = ();
    fn read_field(_: &pack_db::Row<'_>, _: usize, _: ()) -> Result<Self, pack_db::RowError> {
        Ok(Self)
    }
}
model! {struct ReadOnlyRecord("readonly_records"){id:Id,value:DecodeOnly}}
#[test]
fn external_read_field_does_not_require_bind_value() -> Result<(), BuildError> {
    assert!(ReadOnlyRecord::table().is_ok());
    assert_eq!(
        <ReadOnlyRecord as pack_db::Model>::field_transport_kind("value"),
        pack_db::TransportKind::Text
    );
    assert!(ReadOnlyRecord::select(PageLimit::new(1).unwrap())?
        .run(Dialect::Sqlite, |_, _, _| Ok::<_, ()>(vec![]))
        .is_ok());
    Ok(())
}

#[test]
fn direct_association_preload_preflights_target_before_link_io() -> Result<(), BuildError> {
    let parent = Item {
        id: Id::new(1).unwrap(),
        value: Id::new(2).unwrap(),
    };
    let relation =
        pack_db::HasMany::new(|v: &Item| v.id, |v: &Item| v.id, Item::id()?, Item::id()?);
    let target =
        pack_db::BelongsTo::new(|v: &Item| v.id, |v: &Blob| v.id, Item::id()?, Blob::id()?);
    let through = relation.through(target);
    let mut links = Item::select(PageLimit::new(2).unwrap())?;
    links.with_dialect(Dialect::Sqlite);
    let mut targets = Blob::select(PageLimit::new(2).unwrap())?;
    targets.with_dialect(Dialect::Sqlite);
    let mut calls = 0;
    let outcome = through.preload_many(&[parent], links, targets, |_, _, _| {
        calls += 1;
        Ok::<_, ()>(vec![])
    });
    assert!(matches!(
        outcome,
        Err(pack_db::PreloadError::Build(BuildError::UnsupportedDialect))
    ));
    assert_eq!(calls, 0);
    Ok(())
}

#[test]
fn compact_transport_validation_matches_legacy_checks() -> Result<(), BuildError> {
    use pack_db::{BindValue, Column, TransportValue};
    struct Encoded {
        legacy: Vec<u8>,
        typed: TransportValue,
    }
    impl BindValue for Encoded {
        fn to_bind_bytes(&self) -> Vec<u8> {
            self.legacy.clone()
        }
        fn to_transport_value(&self) -> TransportValue {
            self.typed.clone()
        }
    }
    let cases = [
        (
            b"text".to_vec(),
            TransportValue::Text(Some(b"text".to_vec())),
            true,
        ),
        (vec![], TransportValue::Text(Some(vec![])), true),
        (
            br"\x00ff".to_vec(),
            TransportValue::Text(Some(br"\x00ff".to_vec())),
            true,
        ),
        (
            br"\x00ff".to_vec(),
            TransportValue::Binary(Some(vec![0, 255])),
            true,
        ),
        (br"\x".to_vec(), TransportValue::Binary(Some(vec![])), true),
        (vec![], TransportValue::Text(None), false),
        (vec![], TransportValue::Binary(None), false),
        (
            b"original".to_vec(),
            TransportValue::Text(Some(b"different".to_vec())),
            false,
        ),
        (
            br"\x00fe".to_vec(),
            TransportValue::Binary(Some(vec![0, 255])),
            false,
        ),
        (vec![], TransportValue::Binary(Some(vec![0; 4096])), false),
    ];
    for (legacy, typed, valid) in cases {
        let expected = legacy.clone();
        let value = Encoded { legacy, typed };
        let mut query = Item::select(PageLimit::new(1).unwrap())?;
        let condition = Column::<Item, Encoded>::new("value")?.eq(&value);
        assert_eq!(condition.transport_values(), vec![value.typed.clone()]);
        let condition = condition.clone().and(condition)?;
        assert_eq!(
            condition.transport_values(),
            vec![value.typed.clone(), value.typed.clone()]
        );
        query.filter(condition)?;
        let mut calls = 0;
        let result = query.run(Dialect::Postgres, |_, params, _| {
            calls += 1;
            assert_eq!(params[0], expected);
            Ok::<_, ()>(vec![])
        });
        if valid {
            assert!(result.is_ok());
            assert_eq!(calls, 1);
        } else {
            assert!(matches!(
                result,
                Err(FetchError::Build(BuildError::InvalidBinding))
            ));
            assert_eq!(calls, 0);
        }
    }
    Ok(())
}
