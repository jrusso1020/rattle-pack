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
