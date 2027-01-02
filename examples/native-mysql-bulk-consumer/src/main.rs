mod bulk_insert;
use pack_db::*;
use pack_mysql_native::Mysql;
fn main() -> u8 {
    if run().is_some() {
        0
    } else {
        1
    }
}
fn run() -> Option<()> {
    let input: u16 = std::env::args().nth(1)?.parse().ok()?;
    let mode = std::env::args().nth(2)?;
    if mode != "create" && mode != "verify" && mode != "reject" {
        return None;
    }
    let db = Mysql::open(input).ok()?;
    if mode == "reject" {
        reject(&db)?;
    } else if mode == "create" {
        bulk_insert::check(&db).ok()?;
    } else {
        bulk_insert::verify(&db).ok()?;
    }
    Some(())
}

fn reject(db: &Mysql) -> Option<()> {
    match db.insert_all(bulk_insert::rows(100, None).ok()?) {
        Err(TransactionError::Operation(WriteError::Adapter(error))) => {
            if format!("{error:?}") != "Unsupported" {
                return None;
            }
        }
        _ => return None,
    }
    let rows = db
        .all(bulk_insert::Row::select(PageLimit::new(32)?).ok()?)
        .ok()?;
    if !rows.is_empty() {
        return None;
    }
    Some(())
}
