use pack_db::{
    model, Database, Dialect, Id, Insert, Order, PageLimit, SavepointError, SavepointSession, Text,
    WriteSession,
};
model! { pub struct SaveRow("portable_savepoint_rows") { pub id:Id,pub label:Text(20) } }
fn err(e: impl std::fmt::Debug) -> String {
    format!("{e:?}")
}
fn id(n: i64) -> Id {
    Id::new(n).unwrap()
}
fn row(n: i64, label: &[u8]) -> Insert<SaveRow> {
    SaveRow::insert()
        .unwrap()
        .set(SaveRow::id().unwrap(), &id(n))
        .unwrap()
        .set(SaveRow::label().unwrap(), &Text::parse(label, 20).unwrap())
        .unwrap()
}
pub fn verify<D: Database>(db: &D) -> Result<(), String>
where
    D::Error: std::fmt::Debug,
{
    let mut q = SaveRow::select(PageLimit::new(8).unwrap()).map_err(err)?;
    q.order_by(&SaveRow::id().map_err(err)?, Order::Asc)
        .map_err(err)?;
    let rows = db.all(q).map_err(err)?;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].id, id(1));
    assert_eq!(rows[0].label, Text::parse(b"seed", 20).unwrap());
    assert_eq!(rows[1].id, id(3));
    assert_eq!(rows[1].label, Text::parse(b"durable", 20).unwrap());
    Ok(())
}
pub fn check<D: Database>(db: &D) -> Result<(), String>
where
    D::Error: std::fmt::Debug,
    D::Tx: SavepointSession + WriteSession,
{
    db.insert(row(1, b"seed")).map_err(err)?;
    db.transaction(|tx| -> Result<(), String> {
        let result = tx.savepoint(|tx| -> Result<(), String> {
            tx.insert(row(2, b"temporary")).map_err(err)?;
            tx.insert(row(1, b"duplicate")).map_err(err)?;
            Ok(())
        });
        assert!(matches!(result, Err(SavepointError::Operation(_))));
        tx.insert(row(3, b"durable")).map_err(err)?;
        let result = tx.savepoint(|tx| -> Result<(), String> {
            tx.insert(row(4, b"outer")).map_err(err)?;
            tx.savepoint(|tx| -> Result<(), String> {
                tx.insert(row(5, b"inner")).map_err(err)?;
                Ok(())
            })
            .map_err(err)?;
            Err("undo outer".into())
        });
        assert!(matches!(result, Err(SavepointError::Operation(_))));
        Ok(())
    })
    .map_err(err)?;
    verify(db)?;
    let result = db.transaction(|tx| -> Result<(), String> {
        let _caught = tx.savepoint(|tx| -> Result<(), String> {
            assert!(tx.insert(row(1, b"caught")).is_err());
            Ok(())
        });
        Ok(())
    });
    if db.dialect() == Dialect::Mysql {
        assert!(result.is_err());
    }
    verify(db)
}
