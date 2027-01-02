use pack_db::{model, BuildError, Database, Delete, Id, PageLimit, WriteOutcome, WriteSession};
model! { pub struct Record("portable_version_deletes") { pub id:Id,pub owner:Id,pub payload:Id,#[lock_version] pub version:Id } }
model! { struct Seed("portable_version_deletes") { id:Id,owner:Id,payload:Id,version:Id } }
model! { pub struct Audit("portable_delete_audit") { pub id:Id,pub value:Id } }
fn error(e: impl std::fmt::Debug) -> String {
    format!("{e:?}")
}
fn id(value: i64) -> Id {
    Id::new(value).unwrap()
}
fn change(
    key: Id,
    owner: Id,
    version: Id,
    version_first: bool,
) -> Result<Delete<Record>, BuildError> {
    let delete = Record::delete(Record::id()?, &key)?;
    if version_first {
        delete
            .expect_version(version)?
            .filter(Record::owner()?, &owner)
    } else {
        delete
            .filter(Record::owner()?, &owner)?
            .expect_version(version)
    }
}
pub fn check<D: Database>(db: &D) -> Result<(), String>
where
    D::Tx: WriteSession,
    D::Error: std::fmt::Debug,
{
    for key in [1, 2, 7, 42] {
        db.insert(
            Seed::insert()
                .map_err(error)?
                .set(Seed::id().map_err(error)?, &id(key))
                .map_err(error)?
                .set(Seed::owner().map_err(error)?, &id(9))
                .map_err(error)?
                .set(Seed::payload().map_err(error)?, &id(70))
                .map_err(error)?
                .set(
                    Seed::version().map_err(error)?,
                    &id(if key == 42 { i64::MAX } else { 1 }),
                )
                .map_err(error)?,
        )
        .map_err(error)?;
    }
    db.insert(
        Audit::insert()
            .map_err(error)?
            .set(Audit::id().map_err(error)?, &id(101))
            .map_err(error)?
            .set(Audit::value().map_err(error)?, &id(5))
            .map_err(error)?,
    )
    .map_err(error)?;
    for first in [false, true] {
        db.transaction(|tx| -> Result<(), String> {
            assert!(matches!(
                tx.delete_checked(change(id(7), id(9), id(2), first).map_err(error)?)
                    .map_err(error)?,
                WriteOutcome::Conflict
            ));
            assert!(matches!(
                tx.delete_checked(change(id(7), id(8), id(1), first).map_err(error)?)
                    .map_err(error)?,
                WriteOutcome::Missing
            ));
            assert!(matches!(
                tx.delete_checked(change(id(99), id(9), id(1), first).map_err(error)?)
                    .map_err(error)?,
                WriteOutcome::Missing
            ));
            let key = id(if first { 2 } else { 1 });
            match tx
                .delete_checked(change(key, id(9), id(1), first).map_err(error)?)
                .map_err(error)?
            {
                WriteOutcome::Applied(row) => {
                    assert_eq!(row.id, key);
                    assert_eq!(row.owner, id(9));
                    assert_eq!(row.version, id(1));
                }
                _ => panic!("owned version delete did not apply"),
            }
            Ok(())
        })
        .map_err(error)?;
    }
    db.transaction(|tx| -> Result<(), String> {
        match tx
            .delete_checked(change(id(42), id(9), id(i64::MAX), true).map_err(error)?)
            .map_err(error)?
        {
            WriteOutcome::Applied(row) => assert_eq!(row.version, id(i64::MAX)),
            _ => panic!("MAX compare-only delete failed"),
        }
        Ok(())
    })
    .map_err(error)?;
    let failed = db.transaction(|tx| -> Result<(), String> {
        tx.update(
            Seed::update(Seed::id().map_err(error)?, &id(7))
                .map_err(error)?
                .set(Seed::payload().map_err(error)?, &id(71))
                .map_err(error)?,
        )
        .map_err(error)?
        .ok_or("missing seed")?;
        match tx
            .delete_checked(change(id(7), id(9), id(1), false).map_err(error)?)
            .map_err(error)?
        {
            WriteOutcome::Applied(row) => assert_eq!(row.payload, id(71)),
            _ => panic!("transactional delete failed"),
        }
        tx.insert(
            Audit::insert()
                .map_err(error)?
                .set(Audit::id().map_err(error)?, &id(101))
                .map_err(error)?
                .set(Audit::value().map_err(error)?, &id(6))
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
    let rows = db
        .all(Record::select(PageLimit::new(8).unwrap()).map_err(error)?)
        .map_err(error)?;
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (rows[0].id, rows[0].owner, rows[0].payload, rows[0].version),
        (id(7), id(9), id(70), id(1))
    );
    let audit = db
        .all(Audit::select(PageLimit::new(8).unwrap()).map_err(error)?)
        .map_err(error)?;
    assert_eq!(audit.len(), 1);
    assert_eq!((audit[0].id, audit[0].value), (id(101), id(5)));
    Ok(())
}
