mod scalar_values;
mod ticket_edits;
mod ticket_pages;
use pack_db::{model, Database, Id, PageLimit, Session, TransactionError, WriteSession};
use pack_mysql_native::{Mysql,Error};
model! { pub struct Item("native_consumer"){pub id:Id,pub value:Id} keys { pub identity(id); } }
fn portable<D: Database>(db: &D)
where
    D::Tx: WriteSession,
    D::Error: std::fmt::Debug,
{
    let id = Id::new(7).unwrap();
    let value = Id::new(11).unwrap();
    let row = db
        .insert(
            Item::insert()
                .unwrap()
                .set(Item::id().unwrap(), &id)
                .unwrap()
                .set(Item::value().unwrap(), &value)
                .unwrap(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(row.value, value);
    for _ in 0..2 {
        // Includes a no-op UPDATE; MySQL changed-row counts are not matched-row counts.
        let row = db
            .update(
                Item::update(Item::id().unwrap(), &id)
                    .unwrap()
                    .set(Item::value().unwrap(), &Id::new(13).unwrap())
                    .unwrap(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(row.value, Id::new(13).unwrap());
    }
    let rows = db
        .all(Item::select(PageLimit::new(8).unwrap()).unwrap())
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].value, Id::new(13).unwrap());
    let rollback = db.transaction(|tx| {
        tx.update(
            Item::update(Item::id().unwrap(), &id)
                .unwrap()
                .set(Item::value().unwrap(), &Id::new(17).unwrap())
                .unwrap(),
        )
        .unwrap();
        Err::<(), _>("synthetic rollback")
    });
    assert!(matches!(
        rollback,
        Err(TransactionError::Operation("synthetic rollback"))
    ));
    let rows = db
        .all(Item::select(PageLimit::new(8).unwrap()).unwrap())
        .unwrap();
    assert_eq!(rows[0].value, Id::new(13).unwrap());
    let removed = db
        .delete(Item::delete(Item::id().unwrap(), &id).unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(removed.id, id);
    assert!(db
        .all(Item::select(PageLimit::new(8).unwrap()).unwrap())
        .unwrap()
        .is_empty());
    db.insert(
        Item::insert()
            .unwrap()
            .set(Item::id().unwrap(), &id)
            .unwrap()
            .set(Item::value().unwrap(), &value)
            .unwrap(),
    )
    .unwrap();
}

fn main()->u8{if run().is_some(){0}else{1}}
fn run()->Option<()>{
 let port:u16=std::env::args().nth(1)?.parse().ok()?;let mode=std::env::args().nth(2)?;
 if mode=="create"{
 let db=Mysql::open(port).ok()?;portable(&db);
 ticket_pages::check(&db).ok()?;
 ticket_edits::check(&db).ok()?;
 ticket_edits::race_checks(&db,false).ok()?;
 scalar_values::check(&db).ok()?;
 let mut tx=db.begin().ok()?;assert!(tx.query("COMMIT",&[],0).is_err());assert_eq!(tx.commit(),Err(Error::Unusable));
 let mut tx=db.begin().ok()?;assert!(tx.insert(Item::insert().ok()?.set(Item::id().ok()?,&Id::new(7)?).ok()?.set(Item::value().ok()?,&Id::new(99)?).ok()?).is_err());assert!(tx.query("SELECT id FROM native_consumer",&[],1).is_err());assert_eq!(tx.commit(),Err(Error::Unusable));
 }else if mode!="verify"{return None;}
 let db=Mysql::open(port).ok()?;ticket_edits::verify(&db).ok()?;scalar_values::verify(&db).ok()?;let rows=db.all(Item::select(PageLimit::new(8)?).ok()?).ok()?;assert_eq!(rows.len(),1);assert_eq!(rows[0].value,Id::new(11)?);Some(())
}
