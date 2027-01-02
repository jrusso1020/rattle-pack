use pack_db::{model, BuildError, Database, Id, PageLimit, Update, WriteOutcome, WriteSession};
model! { pub struct Ticket("portable_owned_edits") { pub id:Id,pub payload:Id,#[lock_version] pub version:Id,pub owner:Id } keys { pub identity(id); } }
model! { pub struct History("portable_owned_history") { pub id:Id,pub ticket:Id,pub version:Id,pub payload:Id } }
// Unversioned fixture-only seed, matching the existing history Peer pattern.
model! { struct Seed("portable_owned_edits") { id:Id,payload:Id,version:Id } }
fn error(e: impl std::fmt::Debug) -> String {
    format!("{e:?}")
}
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Applied,
    Conflict,
    Missing,
}
fn owned_change(
    id: Id,
    owner: Id,
    expected: Id,
    payload: Id,
    version_first: bool,
) -> Result<Update<Ticket>, BuildError> {
    let change = Ticket::update(Ticket::id()?, &id)?;
    let change = if version_first {
        change
            .expect_version(expected)?
            .filter(Ticket::owner()?, &owner)?
    } else {
        change
            .filter(Ticket::owner()?, &owner)?
            .expect_version(expected)?
    };
    change.set(Ticket::payload()?, &payload)
}
fn owned_edit<D: Database>(
    db: &D,
    id: Id,
    owner: Id,
    expected: Id,
    payload: Id,
    version_first: bool,
) -> Result<Outcome, String>
where
    D::Tx: WriteSession,
    D::Error: std::fmt::Debug,
{
    db.transaction(|tx| -> Result<Outcome, String> {
        match tx
            .update_checked(
                owned_change(id, owner, expected, payload, version_first).map_err(error)?,
            )
            .map_err(error)?
        {
            WriteOutcome::Applied(row) => {
                assert_eq!(row.owner, owner);
                assert_eq!(row.payload, payload);
                assert_eq!(
                    row.version,
                    Id::new(expected.get().checked_add(1).unwrap()).unwrap()
                );
                Ok(Outcome::Applied)
            }
            WriteOutcome::Conflict => Ok(Outcome::Conflict),
            WriteOutcome::Missing => Ok(Outcome::Missing),
        }
    })
    .map_err(error)
}
pub fn check<D: Database>(db: &D) -> Result<(), String>
where
    D::Tx: WriteSession,
    D::Error: std::fmt::Debug,
{
    let id = Id::new(7).unwrap();
    let owner = Id::new(9).unwrap();
    db.insert(
        Ticket::insert()
            .map_err(error)?
            .set(Ticket::id().map_err(error)?, &id)
            .map_err(error)?
            .set(Ticket::payload().map_err(error)?, &Id::new(70).unwrap())
            .map_err(error)?,
    )
    .map_err(error)?;
    db.insert(
        Seed::insert()
            .map_err(error)?
            .set(Seed::id().map_err(error)?, &Id::new(42).unwrap())
            .map_err(error)?
            .set(Seed::payload().map_err(error)?, &Id::new(10).unwrap())
            .map_err(error)?
            .set(Seed::version().map_err(error)?, &Id::new(i64::MAX).unwrap())
            .map_err(error)?,
    )
    .map_err(error)?;
    db.insert(
        History::insert()
            .map_err(error)?
            .set(History::id().map_err(error)?, &Id::new(101).unwrap())
            .map_err(error)?
            .set(History::ticket().map_err(error)?, &id)
            .map_err(error)?
            .set(History::version().map_err(error)?, &Id::new(1).unwrap())
            .map_err(error)?
            .set(History::payload().map_err(error)?, &Id::new(70).unwrap())
            .map_err(error)?,
    )
    .map_err(error)?;
    assert_eq!(
        owned_edit(
            db,
            id,
            owner,
            Id::new(1).unwrap(),
            Id::new(71).unwrap(),
            false
        )?,
        Outcome::Applied
    );
    assert_eq!(
        owned_edit(
            db,
            id,
            owner,
            Id::new(2).unwrap(),
            Id::new(71).unwrap(),
            true
        )?,
        Outcome::Applied
    );
    assert_eq!(
        owned_edit(
            db,
            id,
            owner,
            Id::new(2).unwrap(),
            Id::new(72).unwrap(),
            false
        )?,
        Outcome::Conflict
    );
    assert_eq!(
        owned_edit(
            db,
            id,
            Id::new(8).unwrap(),
            Id::new(3).unwrap(),
            Id::new(72).unwrap(),
            false
        )?,
        Outcome::Missing
    );
    assert_eq!(
        owned_edit(
            db,
            Id::new(99).unwrap(),
            owner,
            Id::new(1).unwrap(),
            Id::new(72).unwrap(),
            false
        )?,
        Outcome::Missing
    );
    assert!(owned_edit(
        db,
        Id::new(42).unwrap(),
        owner,
        Id::new(i64::MAX).unwrap(),
        Id::new(99).unwrap(),
        false
    )
    .is_err());
    let failed = db.transaction(|tx| -> Result<(), String> {
        assert!(matches!(
            tx.update_checked(
                owned_change(id, owner, Id::new(3).unwrap(), Id::new(72).unwrap(), false)
                    .map_err(error)?
            )
            .map_err(error)?,
            WriteOutcome::Applied(_)
        ));
        tx.insert(
            History::insert()
                .map_err(error)?
                .set(History::id().map_err(error)?, &Id::new(101).unwrap())
                .map_err(error)?
                .set(History::ticket().map_err(error)?, &id)
                .map_err(error)?
                .set(History::version().map_err(error)?, &Id::new(4).unwrap())
                .map_err(error)?
                .set(History::payload().map_err(error)?, &Id::new(72).unwrap())
                .map_err(error)?,
        )
        .map_err(error)?;
        Ok(())
    });
    assert!(failed.is_err());
    verify(db)
}
pub fn verify<D: Database>(db: &D) -> Result<(), String>
where
    D::Error: std::fmt::Debug,
{
    let row = db
        .optional(
            Ticket::identity()
                .map_err(error)?
                .select(Id::new(7).unwrap())
                .map_err(error)?,
        )
        .map_err(error)?
        .ok_or("missing owned edit")?;
    assert_eq!(row.owner, Id::new(9).unwrap());
    assert_eq!(row.payload, Id::new(71).unwrap());
    assert_eq!(row.version, Id::new(3).unwrap());
    let max = db
        .optional(
            Ticket::identity()
                .map_err(error)?
                .select(Id::new(42).unwrap())
                .map_err(error)?,
        )
        .map_err(error)?
        .ok_or("missing owned MAX")?;
    assert_eq!(max.owner, Id::new(9).unwrap());
    assert_eq!(max.payload, Id::new(10).unwrap());
    assert_eq!(max.version, Id::new(i64::MAX).unwrap());
    let rows = db
        .all(History::select(PageLimit::new(4).unwrap()).map_err(error)?)
        .map_err(error)?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, Id::new(101).unwrap());
    assert_eq!(rows[0].ticket, Id::new(7).unwrap());
    assert_eq!(rows[0].version, Id::new(1).unwrap());
    assert_eq!(rows[0].payload, Id::new(70).unwrap());
    Ok(())
}
