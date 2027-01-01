mod savepoint_recovery;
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
    if mode != "create" && mode != "verify" {
        return None;
    }
    let db = Mysql::open(input).ok()?;
    if mode == "create" {
        savepoint_recovery::check(&db).ok()?;
    } else {
        savepoint_recovery::verify(&db).ok()?;
    }
    Some(())
}
