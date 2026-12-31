//! Same public application source for Cargo and the fresh native SQLite consumer.
use pack_db::*;
use pack_sqlite_typed::TypedSqlite;
model! {pub struct TxRecord("typed_transactions"){pub id:Id,pub payload:Option<Binary>(8),pub label:Text(8)}}
model! {pub struct NarrowTxRecord("typed_transactions"){pub id:Id,pub payload:Option<Binary>(2),pub label:Text(8)}}
fn insert(id: i64, raw: &[u8]) -> Insert<TxRecord> {
    TxRecord::insert()
        .unwrap()
        .set(TxRecord::id().unwrap(), &Id::new(id).unwrap())
        .unwrap()
        .set(TxRecord::payload().unwrap(), &Binary::new(raw).unwrap())
        .unwrap()
        .set(
            TxRecord::label().unwrap(),
            &Text::parse(br"\x00ff", 8).unwrap(),
        )
        .unwrap()
}
fn clear(id: i64) -> Update<TxRecord> {
    TxRecord::update(TxRecord::id().unwrap(), &Id::new(id).unwrap())
        .unwrap()
        .set_null(TxRecord::payload().unwrap())
        .unwrap()
}
pub fn verify(db: &TypedSqlite) {
    for (id, raw) in [(1, vec![0, 255, 128, 0]), (2, vec![])] {
        let row = db
            .find(
                TxRecord::table().unwrap(),
                TxRecord::id().unwrap(),
                &Id::new(id).unwrap(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(row.payload, Some(Binary::new(&raw).unwrap()));
        assert_eq!(row.label, Text::parse(br"\x00ff", 8).unwrap());
    }
    for id in [3, 4] {
        assert!(db
            .find(
                TxRecord::table().unwrap(),
                TxRecord::id().unwrap(),
                &Id::new(id).unwrap()
            )
            .unwrap()
            .is_none());
    }
}
pub fn check(db: &TypedSqlite) {
    db.insert(insert(1, &[])).unwrap();
    let mut tx = db.begin().unwrap();
    let change = TxRecord::update(TxRecord::id().unwrap(), &Id::new(1).unwrap())
        .unwrap()
        .set(
            TxRecord::payload().unwrap(),
            &Binary::new(&[0, 255, 128, 0]).unwrap(),
        )
        .unwrap();
    tx.update_with_key(change, TxRecord::id().unwrap())
        .unwrap()
        .unwrap();
    let row = tx
        .find(
            TxRecord::table().unwrap(),
            TxRecord::id().unwrap(),
            &Id::new(1).unwrap(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(row.payload, Some(Binary::new(&[0, 255, 128, 0]).unwrap()));
    tx.insert(insert(2, &[])).unwrap();
    tx.commit().unwrap();
    verify(db);
    let mut tx = db.begin().unwrap();
    tx.update_with_key(clear(1), TxRecord::id().unwrap())
        .unwrap()
        .unwrap();
    assert!(tx
        .find(
            TxRecord::table().unwrap(),
            TxRecord::id().unwrap(),
            &Id::new(1).unwrap()
        )
        .unwrap()
        .unwrap()
        .payload
        .is_none());
    tx.insert(insert(3, &[])).unwrap();
    tx.rollback().unwrap();
    verify(db);
    let mut tx = db.begin().unwrap();
    tx.update_with_key(clear(1), TxRecord::id().unwrap())
        .unwrap()
        .unwrap();
    assert!(tx.insert(insert(2, &[])).is_err());
    assert!(tx
        .find(
            TxRecord::table().unwrap(),
            TxRecord::id().unwrap(),
            &Id::new(1).unwrap()
        )
        .is_err());
    assert!(tx.insert(insert(4, &[])).is_err());
    assert!(tx.commit().is_err());
    verify(db);
    {
        let mut tx = db.begin().unwrap();
        tx.update_with_key(clear(1), TxRecord::id().unwrap())
            .unwrap()
            .unwrap();
    }
    verify(db);
    let mut tx = db.begin().unwrap();
    tx.update_with_key(clear(2), TxRecord::id().unwrap())
        .unwrap()
        .unwrap();
    assert!(tx
        .find(
            NarrowTxRecord::table().unwrap(),
            NarrowTxRecord::id().unwrap(),
            &Id::new(1).unwrap()
        )
        .is_err());
    assert!(tx.commit().is_err());
    verify(db);
}
