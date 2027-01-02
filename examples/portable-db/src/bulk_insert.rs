use pack_db::{model, BulkSession, Database, Id, Insert, PageLimit};
model! { pub struct Row("portable_bulk_rows") { pub id:Id,pub value:Id,pub optional:Option<Id> } }
fn error(e: impl std::fmt::Debug) -> String {
    format!("{e:?}")
}
fn id(v: i64) -> Id {
    Id::new(v).unwrap()
}
pub fn rows(start: i64, duplicate: Option<usize>) -> Result<Vec<Insert<Row>>, String> {
    let mut result = Vec::new();
    for index in 0..17 {
        let row = Row::insert()
            .map_err(error)?
            .set(
                Row::id().map_err(error)?,
                &id(if duplicate == Some(index) {
                    1
                } else {
                    start + index as i64
                }),
            )
            .map_err(error)?
            .set(Row::value().map_err(error)?, &id(9))
            .map_err(error)?;
        let row = if index % 2 == 0 {
            row.set_null(Row::optional().map_err(error)?)
        } else {
            row.set(Row::optional().map_err(error)?, &id(8))
        }
        .map_err(error)?;
        result.push(row);
    }
    Ok(result)
}
pub fn check<D: Database>(db: &D) -> Result<(), String>
where
    D::Tx: BulkSession,
    D::Error: std::fmt::Debug,
{
    assert_eq!(db.insert_all::<Row>(Vec::new()).map_err(error)?, 0);
    let batch = rows(1, None)?;
    let chunks = Insert::batch(rows(1, None)?).map_err(error)?;
    assert_eq!(chunks.len(), 4);
    assert_eq!(
        chunks
            .iter()
            .map(|chunk| chunk.bindings().len())
            .collect::<Vec<_>>(),
        vec![15, 15, 15, 6]
    );
    assert_eq!(db.insert_all(batch).map_err(error)?, 17);
    for collision in [8, 16] {
        assert!(db.insert_all(rows(100, Some(collision))?).is_err());
        verify(db)?;
    }
    Ok(())
}
pub fn verify<D: Database>(db: &D) -> Result<(), String>
where
    D::Error: std::fmt::Debug,
{
    let rows = db
        .all(Row::select(PageLimit::new(32).unwrap()).map_err(error)?)
        .map_err(error)?;
    assert_eq!(rows.len(), 17);
    for key in 1..=17 {
        let row = rows.iter().find(|row| row.id == id(key)).unwrap();
        assert_eq!(row.value, id(9));
        assert_eq!(row.optional, if key % 2 == 1 { None } else { Some(id(8)) });
    }
    Ok(())
}
