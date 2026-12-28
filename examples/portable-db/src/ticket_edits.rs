use pack_db::{model, Database, Id, PageLimit, WriteOutcome, WriteSession};
model! { pub struct Ticket("portable_edits") { pub id: Id, pub payload: Id, #[lock_version] pub version: Id } keys { pub identity(id); } }
model! { pub struct History("portable_history") { pub id: Id, pub ticket: Id, pub version: Id, pub payload: Id } }
fn error(e: impl std::fmt::Debug) -> String {
    format!("{e:?}")
}
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Applied,
    Conflict,
    Missing,
}
fn edit<D: Database>(
    db: &D,
    id: Id,
    expected: Id,
    payload: Id,
    revision: Id,
) -> Result<Outcome, String>
where
    D::Tx: WriteSession,
    D::Error: std::fmt::Debug,
{
    db.transaction(|tx| -> Result<Outcome, String> {
        let update = Ticket::update(Ticket::id().map_err(error)?, &id)
            .map_err(error)?
            .expect_version(expected)
            .map_err(error)?
            .set(Ticket::payload().map_err(error)?, &payload)
            .map_err(error)?;
        match tx.update_checked(update).map_err(error)? {
            WriteOutcome::Applied(ticket) => {
                tx.insert(
                    History::insert()
                        .map_err(error)?
                        .set(History::id().map_err(error)?, &revision)
                        .map_err(error)?
                        .set(History::ticket().map_err(error)?, &ticket.id)
                        .map_err(error)?
                        .set(History::version().map_err(error)?, &ticket.version)
                        .map_err(error)?
                        .set(History::payload().map_err(error)?, &ticket.payload)
                        .map_err(error)?,
                )
                .map_err(error)?
                .ok_or("missing history")?;
                Ok(Outcome::Applied)
            }
            WriteOutcome::Conflict => Ok(Outcome::Conflict),
            WriteOutcome::Missing => Ok(Outcome::Missing),
        }
    })
    .map_err(error)
}
pub fn verify<D: Database>(db: &D) -> Result<(), String>
where
    D::Error: std::fmt::Debug,
{
    let ticket = db
        .optional(
            Ticket::identity()
                .map_err(error)?
                .select(Id::new(1).unwrap())
                .map_err(error)?,
        )
        .map_err(error)?
        .ok_or("missing ticket")?;
    assert_eq!(ticket.payload, Id::new(20).unwrap());
    assert_eq!(ticket.version, Id::new(2).unwrap());
    let history = db
        .all(History::select(PageLimit::new(10).unwrap()).map_err(error)?)
        .map_err(error)?;
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].id, Id::new(101).unwrap());
    assert_eq!(history[0].ticket, ticket.id);
    assert_eq!(history[0].version, ticket.version);
    assert_eq!(history[0].payload, ticket.payload);
    let max = db
        .optional(
            Ticket::identity()
                .map_err(error)?
                .select(Id::new(42).unwrap())
                .map_err(error)?,
        )
        .map_err(error)?
        .ok_or("missing max fixture")?;
    assert_eq!(max.payload, Id::new(10).unwrap());
    assert_eq!(max.version, Id::new(i64::MAX).unwrap());
    Ok(())
}
pub fn check<D: Database>(db: &D) -> Result<(), String>
where
    D::Tx: WriteSession,
    D::Error: std::fmt::Debug,
{
    let id = Id::new(1).unwrap();
    db.insert(
        Ticket::insert()
            .map_err(error)?
            .set(Ticket::id().map_err(error)?, &id)
            .map_err(error)?
            .set(Ticket::payload().map_err(error)?, &Id::new(10).unwrap())
            .map_err(error)?,
    )
    .map_err(error)?;
    assert_eq!(
        edit(
            db,
            id,
            Id::new(1).unwrap(),
            Id::new(20).unwrap(),
            Id::new(101).unwrap()
        )?,
        Outcome::Applied
    );
    assert_eq!(
        edit(
            db,
            id,
            Id::new(1).unwrap(),
            Id::new(30).unwrap(),
            Id::new(102).unwrap()
        )?,
        Outcome::Conflict
    );
    verify(db)?;
    assert_eq!(
        edit(
            db,
            id,
            Id::new(i64::MAX).unwrap(),
            Id::new(30).unwrap(),
            Id::new(102).unwrap()
        )?,
        Outcome::Conflict
    );
    assert_eq!(
        edit(
            db,
            Id::new(99).unwrap(),
            Id::new(1).unwrap(),
            Id::new(30).unwrap(),
            Id::new(102).unwrap()
        )?,
        Outcome::Missing
    );
    assert!(edit(
        db,
        id,
        Id::new(2).unwrap(),
        Id::new(40).unwrap(),
        Id::new(101).unwrap()
    )
    .is_err());
    verify(db)?;
    assert!(edit(
        db,
        Id::new(42).unwrap(),
        Id::new(i64::MAX).unwrap(),
        Id::new(99).unwrap(),
        Id::new(103).unwrap()
    )
    .is_err());
    verify(db)
}
