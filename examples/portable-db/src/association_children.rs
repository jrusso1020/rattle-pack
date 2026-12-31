use pack_db::{associations, model, Database, Id, Order, PageLimit};
model! { pub struct Family("portable_families") { pub id: Id } }
model! { pub struct Child("portable_children") { pub id: Id, pub family: Option<Id>, pub scope: Id, pub value: Option<Id> } }
associations! { has_many Family::children(id) => Child::parent(family?); }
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
    for parent in [1, 2, 3] {
        let mut query = Child::select(PageLimit::new(8).unwrap()).map_err(error)?;
        query
            .filter(Child::scope().map_err(error)?.eq(&id(9)))
            .map_err(error)?;
        query
            .order_by(&Child::id().map_err(error)?, Order::Asc)
            .map_err(error)?;
        let rows = db
            .children(
                &Family::children().map_err(error)?,
                &Family { id: id(parent) },
                query,
            )
            .map_err(error)?;
        let expected = if parent == 2 { vec![2, 4] } else { vec![] };
        assert_eq!(
            rows.iter().map(|r| r.id.get()).collect::<Vec<_>>(),
            expected
        );
        for row in &rows {
            assert_eq!(row.family, Some(id(parent)));
            assert_eq!(row.scope, id(9));
        }
        if parent == 2 {
            assert_eq!(rows[0].value, None);
            assert_eq!(rows[1].value, Some(id(7)));
        }
    }
    Ok(())
}
