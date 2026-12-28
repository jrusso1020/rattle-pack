mod generated_values;
use pack_db::{model,Database,Session,WriteSession,Id,PageLimit};
use pack_mysql_native::Mysql;
model!{pub struct Caller("portable_generated"){pub id:Id,pub payload:Id,pub stamp:Id}}
model!{pub struct Side("native_generated_side_rows"){pub id:Id,pub parent:Id,pub payload:Id}}
model!{pub struct Overflow("native_generated_overflow"){#[generated]pub id:Id,pub payload:Id}}
fn generated_native_checks(db:&Mysql)->Option<()>{
 let rows=db.all(generated_values::Generated::select(PageLimit::new(5)?).ok()?).ok()?;
 let parent=rows.iter().find(|r|r.payload==Id::new(7).unwrap())?;
 let mut side=Side::select(PageLimit::new(2)?).ok()?;side.eq(&Side::payload().ok()?,&Id::new(7)?).ok()?;
 let children=db.all(side).ok()?;assert_eq!(children.len(),1);assert_eq!(children[0].parent,parent.id);assert_ne!(children[0].id,parent.id);assert!(children[0].id.get()>=9000);
 let explicit=db.insert(Caller::insert().ok()?.set(Caller::id().ok()?,&Id::new(10000)?).ok()?.set(Caller::payload().ok()?,&Id::new(11)?).ok()?).ok()??;
 assert_eq!(explicit.id,Id::new(10000)?);assert_eq!(explicit.stamp,Id::new(19)?);
 db.delete(Caller::delete(Caller::id().ok()?,&explicit.id).ok()?).ok()??;
 assert!(db.insert(Caller::insert().ok()?.set(Caller::payload().ok()?,&Id::new(13)?).ok()?).is_err());
 assert!(db.insert(Overflow::insert().ok()?.set(Overflow::payload().ok()?,&Id::new(31)?).ok()?).is_err());
 assert!(db.all(Overflow::select(PageLimit::new(1)?).ok()?).ok()?.is_empty());
 generated_values::verify(db).ok()?;Some(())
}
fn main()->u8{if run().is_some(){0}else{1}}
fn run()->Option<()>{
 let port=std::env::args().nth(1)?.parse().ok()?;let mode=std::env::args().nth(2)?;
 let db=Mysql::open(port).ok()?;
 if mode=="create"{generated_values::check(&db).ok()?;generated_native_checks(&db)?;}else if mode!="verify"{return None;}
 generated_values::verify(&db).ok()?;
 assert!(db.all(Overflow::select(PageLimit::new(1)?).ok()?).ok()?.is_empty());Some(())
}
