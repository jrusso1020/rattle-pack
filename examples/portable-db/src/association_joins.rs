use pack_db::{associations, model, Database, Id, Order, PageLimit};
model! { pub struct JoinFamily("portable_families") { pub id: Id } }
model! { pub struct JoinChild("portable_children") { pub id: Id, pub family: Option<Id>, pub scope: Id, pub value: Option<Id> } }
associations! { has_many JoinFamily::children(id) => JoinChild::parent(family?); }
fn error(e: impl std::fmt::Debug) -> String {
    format!("{e:?}")
}
fn id(n: i64) -> Id {
    Id::new(n).unwrap()
}
pub fn check<D: Database>(db: &D) -> Result<(), String>
where
    D::Error: std::fmt::Debug,
{
    let root = || -> Result<_, String> {
        let mut query = JoinFamily::select(PageLimit::new(8).unwrap()).map_err(error)?;
        query
            .filter(JoinFamily::id().map_err(error)?.lt(&id(4)))
            .map_err(error)?;
        query
            .order_by(&JoinFamily::id().map_err(error)?, Order::Asc)
            .map_err(error)?;
        Ok(query)
    };
    let mut inner = root()?
        .inner_join(JoinFamily::children().map_err(error)?)
        .map_err(error)?;
    inner
        .on(JoinChild::scope().map_err(error)?.eq(&id(9)))
        .map_err(error)?;
    inner
        .order_by(&JoinChild::id().map_err(error)?, Order::Asc)
        .map_err(error)?;
    let rows = db.all(inner).map_err(error)?;
    assert_eq!(
        rows.iter()
            .map(|(p, c)| (p.id.get(), c.id.get()))
            .collect::<Vec<_>>(),
        vec![(2, 2), (2, 4)]
    );
    assert_eq!(rows[0].1.value, None);
    assert_eq!(rows[1].1.value, Some(id(7)));
    let mut left = root()?
        .left_join(JoinFamily::children().map_err(error)?)
        .map_err(error)?;
    left.on(JoinChild::scope().map_err(error)?.eq(&id(9)))
        .map_err(error)?;
    left.order_by(&JoinChild::id().map_err(error)?, Order::Asc)
        .map_err(error)?;
    let rows = db.all(left).map_err(error)?;
    assert_eq!(
        rows.iter()
            .map(|(p, c)| (p.id.get(), c.as_ref().map(|c| c.id.get())))
            .collect::<Vec<_>>(),
        vec![(1, None), (2, Some(2)), (2, Some(4)), (3, None)]
    );
    for (parent, child) in rows {
        if let Some(child) = child {
            assert_eq!(child.family, Some(parent.id));
            assert_eq!(child.scope, id(9));
        }
    }
    Ok(())
}
