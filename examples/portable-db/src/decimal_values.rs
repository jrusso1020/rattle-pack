use pack_db::{model, validate, Database, Decimal, Id, Order, PageLimit, Session, WriteSession};
model! { pub struct Invoice("portable_invoices") { pub id: Id, #[validate(validate::decimal(18,4))] pub amount: Decimal, #[validate(validate::decimal(18,4))] pub rebate: Option<Decimal> } }
fn dec(bytes: &[u8]) -> Decimal {
    Decimal::parse(bytes).unwrap()
}
fn error(e: impl std::fmt::Debug) -> String {
    format!("{e:?}")
}
pub fn check<D: Database>(db: &D) -> Result<(), String>
where
    D::Error: std::fmt::Debug,
    D::Tx: WriteSession,
{
    assert_eq!(dec(b"1.25"), dec(b"1.2500"));
    assert_ne!(dec(b"900719925474.0992"), dec(b"900719925474.0993"));
    for invalid in [b"100000000000000.0000".as_slice(), b"99999999999999.00001"] {
        assert!(Invoice::amount().map_err(error)?.cast(invalid).is_err());
        assert!(Invoice::insert()
            .map_err(error)?
            .set(Invoice::amount().map_err(error)?, &dec(invalid))
            .is_err());
    }
    let first = db
        .insert(
            Invoice::insert()
                .map_err(error)?
                .set(Invoice::id().map_err(error)?, &Id::new(1).unwrap())
                .map_err(error)?,
        )
        .map_err(error)?
        .ok_or("missing default invoice")?;
    assert_eq!(first.amount, dec(b"12.3400"));
    assert_eq!(first.rebate, Some(dec(b"1.2500")));
    for (id, value) in [
        (2, b"900719925474.0992".as_slice()),
        (3, b"900719925474.0993"),
        (4, b"-0.0123"),
    ] {
        db.insert(
            Invoice::insert()
                .map_err(error)?
                .set(Invoice::id().map_err(error)?, &Id::new(id).unwrap())
                .map_err(error)?
                .set(Invoice::amount().map_err(error)?, &dec(value))
                .map_err(error)?
                .set_null(Invoice::rebate().map_err(error)?)
                .map_err(error)?,
        )
        .map_err(error)?;
    }
    db.update(
        Invoice::update(Invoice::id().map_err(error)?, &Id::new(1).unwrap())
            .map_err(error)?
            .set(Invoice::amount().map_err(error)?, &dec(b"-123.4500"))
            .map_err(error)?,
    )
    .map_err(error)?
    .ok_or("missing edited invoice")?;
    let mut tx = db.begin().map_err(error)?;
    let changed = tx
        .update(
            Invoice::update(Invoice::id().map_err(error)?, &Id::new(1).unwrap())
                .map_err(error)?
                .set(Invoice::amount().map_err(error)?, &dec(b"42.0000"))
                .map_err(error)?,
        )
        .map_err(error)?
        .ok_or("missing rollback invoice")?;
    assert_eq!(changed.amount, dec(b"42"));
    tx.rollback().map_err(error)?;
    verify(db)
}
pub fn verify<D: Database>(db: &D) -> Result<(), String>
where
    D::Error: std::fmt::Debug,
{
    let mut q = Invoice::select(PageLimit::new(5).unwrap()).map_err(error)?;
    q.order_by(&Invoice::id().map_err(error)?, Order::Asc)
        .map_err(error)?;
    let rows = db.all(q).map_err(error)?;
    assert_eq!(rows.len(), 4);
    for (index, value) in [
        b"-123.4500".as_slice(),
        b"900719925474.0992",
        b"900719925474.0993",
        b"-0.0123",
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(rows[index].id, Id::new(index as i64 + 1).unwrap());
        assert_eq!(rows[index].amount, dec(value));
        assert_eq!(
            rows[index].rebate,
            if index == 0 {
                Some(dec(b"1.2500"))
            } else {
                None
            }
        );
    }
    for (id, value) in [
        (2, b"900719925474.0992".as_slice()),
        (3, b"900719925474.0993"),
    ] {
        let mut q = Invoice::select(PageLimit::new(1).unwrap()).map_err(error)?;
        q.eq(&Invoice::id().map_err(error)?, &Id::new(id).unwrap())
            .map_err(error)?;
        let rows = db.all(q).map_err(error)?;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, Id::new(id).unwrap());
        assert_eq!(rows[0].amount, dec(value));
    }
    Ok(())
}
