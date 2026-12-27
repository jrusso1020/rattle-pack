use pack_db::{model, Database, Id, PageLimit, WriteSession, TransactionError};
use pack_mysql_native::Mysql;
model!{pub struct Entry("native_consumer"){pub id:Id,pub value:Id}}
fn run()->Option<()>{
 let port=std::env::args().nth(1)?.parse().ok()?;let mode=std::env::args().nth(2)?;
 let db=Mysql::open(port).ok()?;
 let insert=|value|Entry::insert().unwrap().set(Entry::id().unwrap(),&Id::new(value).unwrap()).unwrap().set(Entry::value().unwrap(),&Id::new(11).unwrap()).unwrap();
 if mode=="create"{
  db.insert(insert(7)).ok()??;
  let result=db.transaction(|tx|{tx.insert(insert(8)).unwrap();Err::<(),_>("rollback")});
  assert!(matches!(result,Err(TransactionError::Operation("rollback"))));
 }else if mode!="verify"{return None;}
 let rows=db.all(Entry::select(PageLimit::new(2)?).ok()?).ok()?;
 if rows.len()==1&&rows[0].id==Id::new(7)?&&rows[0].value==Id::new(11)?{Some(())}else{None}
}
fn main()->u8{if run().is_some(){0}else{1}}
