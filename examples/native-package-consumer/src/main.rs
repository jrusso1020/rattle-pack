extern crate pack_db;
mod adapter {pub use pack_sqlite::Sqlite;}
mod blob;
use pack_db::{Database, Migration, Session};
use pack_sqlite::Sqlite;
fn main() -> u8 {
    if run().is_some() { 0 } else { 1 }
}
fn run() -> Option<()> {
    let path = std::env::args().nth(1)?;
    let mode = std::env::args().nth(2)?;
    let db = Sqlite::open(path).ok()?;
    db.migrate(&[Migration::new(1, "consumer", "CREATE TABLE public.consumer(id INTEGER PRIMARY KEY)")]).ok()?;
    if mode == "create" {
        db.transaction(|tx| tx.query("INSERT INTO public.consumer VALUES(?1)", &[b"17".as_slice()], 0)).ok()?;
    } else if mode != "verify" { return None; }
    let rows = db.select("SELECT id FROM public.consumer", &[], 1).ok()?;
    if rows != vec![vec![Some(b"17".to_vec())]] { return None; }
    blob::check();
    Some(())
}
