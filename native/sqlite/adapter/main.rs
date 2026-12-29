mod blob;
mod boundary;
mod adapter;
mod driver;
mod lifecycle;
use pack_db::{model,Database,Id,Text,Migration,Session,WriteSession,SavepointSession,SavepointError,PageLimit};
use adapter::Sqlite;
model! {pub struct Entry("entry") {#[generated] pub id:Id,pub body:Text(32),pub version:Id}}
fn exercise()->Option<()> {
 let file=std::env::args().nth(1)?;let db=Sqlite::open(file).ok()?;
 let first=Migration::new(1,"entry","CREATE TABLE public.entry(id INTEGER PRIMARY KEY,body TEXT NOT NULL,version INTEGER NOT NULL DEFAULT 1)");
 db.migrate(&[first.clone()]).ok()?;
 let body=Text::parse(b"original",32).ok()?;
 let entry=db.insert(Entry::insert().ok()?.set(Entry::body().ok()?,&body).ok()?).ok()??;
 let mut query=Entry::select(PageLimit::new(3)?).ok()?;query.eq(&Entry::id().ok()?,&entry.id).ok()?;
 let rows=db.all(query).ok()?;if rows.len()!=1{return None;}
 let mut tx=db.begin().ok()?;
 let rollback=tx.savepoint(|inner|{inner.query("UPDATE public.entry SET body='discard'",&[],0).map_err(|_|())?;Err::<(),()>(())});
 if !matches!(rollback,Err(SavepointError::Operation(()))){return None;}
 tx.commit().ok()?;
 let second=Migration::new(2,"failure","CREATE TABLE public.partial(id INTEGER); INSERT INTO public.absent VALUES(1)");if db.migrate(&[first.clone(),second]).is_ok(){return None;}
 if db.migration_status(&[first]).ok()?.current()!=1{return None;}
 let mut tx=db.begin().ok()?;if tx.query("SELECT * FROM public.partial",&[],1).is_ok(){return None;}tx.rollback().ok()?;
 Some(())
}
fn main()->u8 {if exercise().is_some() && lifecycle::run().is_some() && {blob::check();true}{0}else{1}}
