mod owned_version_delete;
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
        owned_version_delete::check(&db).ok()?;
    } else {
        owned_version_delete::verify(&db).ok()?;
    }
    Some(())
}
