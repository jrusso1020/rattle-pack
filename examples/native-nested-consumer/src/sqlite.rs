mod nested_create;
use pack_sqlite::Sqlite;
fn main() -> u8 {
    if run().is_some() {
        0
    } else {
        1
    }
}
fn run() -> Option<()> {
    let input = std::env::args().nth(1)?;
    let mode = std::env::args().nth(2)?;
    if mode != "create" && mode != "verify" {
        return None;
    }
    let db = Sqlite::open(&input).ok()?;
    if mode == "create" {
        nested_create::check(&db).ok()?;
        nested_create::savepoints(&db).ok()?;
    } else {
        nested_create::verify(&db).ok()?;
    }
    Some(())
}
