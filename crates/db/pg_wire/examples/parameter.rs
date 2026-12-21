//! Use with a disposable loopback PostgreSQL session. Requires no tables.
use pack_pg_wire::LocalRepo;
fn main() {
    let repo = LocalRepo::new(5432, "pack", "pack_app").unwrap();
    let value = b"it's a parameter";
    let row = repo
        .query_one("SELECT $1::text", &[value])
        .unwrap()
        .unwrap();
    assert_eq!(row.len(), 1);
    assert_eq!(row[0].as_deref(), Some(value.as_slice()));
    let fields = repo
        .query_nullable("SELECT $1::text, $2::text", &[None, Some(b"")], 1)
        .unwrap();
    assert!(fields[0][0].is_none() && fields[0][1].as_ref().unwrap().is_empty());
    let state = repo
        .select("SELECT current_setting('transaction_read_only')", &[], 1)
        .unwrap();
    assert!(state[0][0].as_deref() == Some(b"on".as_slice()));
    println!("PostgreSQL echoed a bound value.");
}
