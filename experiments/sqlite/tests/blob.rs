extern crate pack_db;
mod adapter {
    pub use pack_sqlite::Sqlite;
}
#[path = "../../../native/sqlite/adapter/blob.rs"]
mod blob;
#[test]
fn public_blob_roundtrip_storage_and_rollback() {
    blob::check();
}

#[test]
fn normalized_blob_budget_boundary() {
    use pack_db::{BindValue, Database, Session, TransportKind, TransportValue};
    let path = std::env::temp_dir().join(format!("p9-budget-{}.db", std::process::id()));
    let db = pack_sqlite::Sqlite::open(path.to_str().unwrap()).unwrap();
    let binary = pack_db::Binary::new(&vec![255; 4095]).unwrap();
    let legacy = binary.to_bind_bytes();
    let typed = [TransportValue::Binary(Some(binary.as_bytes().to_vec()))];
    let formats = vec![TransportKind::Binary; 64];
    let columns = vec!["?1"; 64].join(",");
    let mut tx = db.begin().unwrap();
    let two = format!("SELECT {columns} FROM (SELECT 1 UNION ALL SELECT 2)");
    let rows = tx
        .select_typed(&two, &[&legacy], &typed, &formats, 2)
        .unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows.iter()
            .flatten()
            .map(|v| v.as_ref().unwrap().len())
            .sum::<usize>(),
        1048576
    );
    let three = format!("SELECT {columns} FROM (SELECT 1 UNION ALL SELECT 2 UNION ALL SELECT 3)");
    assert!(tx
        .select_typed(&three, &[&legacy], &typed, &formats, 3)
        .is_err());
    assert!(tx.commit().is_err());
    std::fs::remove_file(path).unwrap();
}
