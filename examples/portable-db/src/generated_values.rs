use pack_db::{model, Database, Id, Order, PageLimit, Session, WriteSession};
model! { pub struct Generated("portable_generated") { #[generated] pub id: Id, pub payload: Id, pub stamp: Id } }
fn error(e: impl std::fmt::Debug) -> String {
    format!("{e:?}")
}
pub fn check<D: Database>(db: &D) -> Result<(), String>
where
    D::Error: std::fmt::Debug,
    D::Tx: WriteSession,
{
    let first = db
        .insert(
            Generated::insert()
                .map_err(error)?
                .set(Generated::payload().map_err(error)?, &Id::new(7).unwrap())
                .map_err(error)?,
        )
        .map_err(error)?
        .ok_or("missing generated row")?;
    assert!(first.id.get() > 0);
    assert_eq!(first.payload, Id::new(7).unwrap());
    assert_eq!(first.stamp, Id::new(19).unwrap());
    let unchanged = db
        .update(
            Generated::update(Generated::id().map_err(error)?, &first.id)
                .map_err(error)?
                .set(Generated::payload().map_err(error)?, &first.payload)
                .map_err(error)?,
        )
        .map_err(error)?
        .ok_or("missing no-op row")?;
    assert_eq!(unchanged.id, first.id);
    assert_eq!(unchanged.stamp, first.stamp);
    assert!(db
        .insert(
            Generated::insert()
                .map_err(error)?
                .set(Generated::payload().map_err(error)?, &first.payload)
                .map_err(error)?
        )
        .is_err());
    let mut tx = db.begin().map_err(error)?;
    let rolled = tx
        .insert(
            Generated::insert()
                .map_err(error)?
                .set(Generated::payload().map_err(error)?, &Id::new(8).unwrap())
                .map_err(error)?,
        )
        .map_err(error)?
        .ok_or("missing rollback row")?;
    assert_ne!(rolled.id, first.id);
    tx.rollback().map_err(error)?;
    let second = db
        .insert(
            Generated::insert()
                .map_err(error)?
                .set(Generated::payload().map_err(error)?, &Id::new(9).unwrap())
                .map_err(error)?,
        )
        .map_err(error)?
        .ok_or("missing second row")?;
    assert_ne!(second.id, first.id);
    assert_eq!(second.payload, Id::new(9).unwrap());
    assert_eq!(second.stamp, Id::new(19).unwrap());
    verify(db)
}
pub fn verify<D: Database>(db: &D) -> Result<(), String>
where
    D::Error: std::fmt::Debug,
{
    let mut q = Generated::select(PageLimit::new(5).unwrap()).map_err(error)?;
    q.order_by(&Generated::payload().map_err(error)?, Order::Asc)
        .map_err(error)?;
    let rows = db.all(q).map_err(error)?;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].payload, Id::new(7).unwrap());
    assert_eq!(rows[1].payload, Id::new(9).unwrap());
    assert_eq!(rows[0].stamp, Id::new(19).unwrap());
    assert_eq!(rows[1].stamp, Id::new(19).unwrap());
    Ok(())
}
