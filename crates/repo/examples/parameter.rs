//! Use with a disposable loopback PostgreSQL session. Requires no tables.
use pack_repo::LocalRepo;
fn main() {
    let repo = LocalRepo::new(5432, "pack", "pack_app").unwrap();
    let value = b"it's a parameter";
    let row = repo
        .query_one("SELECT $1::text", &[value])
        .unwrap()
        .unwrap();
    assert_eq!(row.len(), 1);
    assert_eq!(row[0].as_deref(), Some(value.as_slice()));
    println!("PostgreSQL echoed a bound value.");
}
