mod association_children;
use pack_mysql_native::Mysql;
fn main() -> u8 {
    if run().is_some() {
        0
    } else {
        1
    }
}
fn run() -> Option<()> {
    let port: u16 = std::env::args().nth(1)?.parse().ok()?;
    let mode = std::env::args().nth(2)?;
    if mode != "create" && mode != "verify" {
        return None;
    }
    let db = Mysql::open(port).ok()?;
    association_children::check(&db).ok()?;
    Some(())
}
