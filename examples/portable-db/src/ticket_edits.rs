use pack_db::{
    model, BuildError, Database, Id, PageLimit, Session, Update, WriteOutcome, WriteSession,
};
model! { pub struct Ticket("portable_edits") { pub id: Id, pub payload: Id, #[lock_version] pub version: Id, pub owner: Id } keys { pub identity(id); } }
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
fn edit_in<S: WriteSession>(
    tx: &mut S,
    id: Id,
    expected: Id,
    payload: Id,
    revision: Id,
) -> Result<Outcome, String>
where
    S::Error: std::fmt::Debug,
{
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
    db.transaction(|tx| edit_in(tx, id, expected, payload, revision))
        .map_err(error)
}
fn verify_base<D: Database>(db: &D) -> Result<(), String>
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
    verify_base(db)?;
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
    verify_base(db)?;
    assert!(edit(
        db,
        Id::new(42).unwrap(),
        Id::new(i64::MAX).unwrap(),
        Id::new(99).unwrap(),
        Id::new(103).unwrap()
    )
    .is_err());
    verify_base(db)?;
    owned_checks(db)
}
// Independent client's unversioned delete, not a versioned-delete capability.
model! { struct Peer("portable_edits") { pub id: Id, pub payload: Id, pub version: Id } }
pub fn race_checks<D: Database>(db: &D, serialized_writer: bool) -> Result<(), String>
where
    D::Tx: WriteSession,
    D::Error: std::fmt::Debug,
{
    for deleted in [true, false] {
        let id = Id::new(if deleted { 50 } else { 51 }).unwrap();
        db.insert(
            Ticket::insert()
                .map_err(error)?
                .set(Ticket::id().map_err(error)?, &id)
                .map_err(error)?
                .set(Ticket::payload().map_err(error)?, &Id::new(10).unwrap())
                .map_err(error)?,
        )
        .map_err(error)?;
        let mut pending = db.begin().map_err(error)?;
        let first = pending
            .optional(
                Ticket::identity()
                    .map_err(error)?
                    .select(id)
                    .map_err(error)?,
            )
            .map_err(error)?
            .ok_or("missing snapshot fixture")?;
        assert_eq!(first.version, Id::new(1).unwrap());
        let peer = || -> Result<(), String> {
            if deleted {
                db.delete(Peer::delete(Peer::id().map_err(error)?, &id).map_err(error)?)
                    .map_err(error)?
                    .ok_or("peer delete missing")?;
            } else {
                assert_eq!(
                    edit(
                        db,
                        id,
                        Id::new(1).unwrap(),
                        Id::new(60).unwrap(),
                        Id::new(151).unwrap()
                    )?,
                    Outcome::Applied
                );
            }
            Ok(())
        };
        let attempt = peer();
        if serialized_writer {
            assert!(
                attempt.is_err(),
                "SQLite BEGIN IMMEDIATE must exclude another writer"
            );
            pending.rollback().map_err(error)?;
            peer()?;
            pending = db.begin().map_err(error)?;
        } else {
            attempt?;
        }
        let outcome = edit_in(
            &mut pending,
            id,
            Id::new(1).unwrap(),
            Id::new(70).unwrap(),
            Id::new(150).unwrap(),
        )?;
        assert_eq!(
            outcome,
            if deleted {
                Outcome::Missing
            } else {
                Outcome::Conflict
            }
        );
        pending.commit().map_err(error)?;
        let mut attempted = History::select(PageLimit::new(2).unwrap()).map_err(error)?;
        attempted
            .eq(&History::id().map_err(error)?, &Id::new(150).unwrap())
            .map_err(error)?;
        assert!(db.all(attempted).map_err(error)?.is_empty());
        if !deleted {
            let changed = db
                .optional(
                    Ticket::identity()
                        .map_err(error)?
                        .select(id)
                        .map_err(error)?,
                )
                .map_err(error)?
                .ok_or("peer edit missing")?;
            assert_eq!(changed.payload, Id::new(60).unwrap());
            assert_eq!(changed.version, Id::new(2).unwrap());
            let history = db
                .delete(
                    History::delete(History::id().map_err(error)?, &Id::new(151).unwrap())
                        .map_err(error)?,
                )
                .map_err(error)?
                .ok_or("peer history missing")?;
            assert_eq!(history.ticket, id);
            assert_eq!(history.version, changed.version);
            assert_eq!(history.payload, changed.payload);
            db.delete(Peer::delete(Peer::id().map_err(error)?, &id).map_err(error)?)
                .map_err(error)?
                .ok_or("cleanup missing")?;
        }
    }
    verify(db)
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
fn owned_checks<D: Database>(db: &D) -> Result<(), String>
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
    verify_base(db)?;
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
    Ok(())
}
