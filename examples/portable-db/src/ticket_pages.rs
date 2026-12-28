use pack_db::{model, Database, Id, Order, PageLimit, WriteSession};
model! { pub struct Ticket("portable_tickets") { pub id: Id, pub queue: Id, pub priority: Id } }
fn error(e: impl std::fmt::Debug) -> String {
    format!("{e:?}")
}
pub fn check<D: Database>(db: &D) -> Result<(), String>
where
    D::Tx: WriteSession,
    D::Error: std::fmt::Debug,
{
    for (id, queue, priority) in [(4, 9, 2), (2, 9, 1), (8, 8, 1), (3, 9, 1), (1, 9, 1)] {
        db.insert(
            Ticket::insert()
                .map_err(error)?
                .set(Ticket::id().map_err(error)?, &Id::new(id).unwrap())
                .map_err(error)?
                .set(Ticket::queue().map_err(error)?, &Id::new(queue).unwrap())
                .map_err(error)?
                .set(
                    Ticket::priority().map_err(error)?,
                    &Id::new(priority).unwrap(),
                )
                .map_err(error)?,
        )
        .map_err(error)?;
    }
    let mut after = None;
    let mut all = Vec::new();
    for expected in [vec![1, 2], vec![3, 4]] {
        let mut query = Ticket::select(PageLimit::new(2).unwrap()).map_err(error)?;
        query
            .filter(Ticket::queue().map_err(error)?.eq(&Id::new(9).unwrap()))
            .map_err(error)?;
        let query = query
            .page_by(
                (
                    Ticket::priority().map_err(error)?,
                    Ticket::id().map_err(error)?,
                ),
                (Order::Asc, Order::Asc),
                after,
            )
            .map_err(error)?;
        let rows = db.all(query).map_err(error)?;
        assert_eq!(
            rows.iter().map(|r| r.id.get()).collect::<Vec<_>>(),
            expected
        );
        let last = rows.last().ok_or("missing page")?;
        after = Some((last.priority, last.id));
        all.extend(rows.into_iter().map(|r| r.id.get()));
    }
    assert_eq!(all, vec![1, 2, 3, 4]);
    Ok(())
}
