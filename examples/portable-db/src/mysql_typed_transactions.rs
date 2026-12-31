//! Same public application source for Cargo and the fresh native MySQL consumer.
use pack_db::*;
use pack_mysql_typed::TypedMysql;
model! {pub struct TxRecord("typed_mysql_transactions"){pub id:Id,pub payload:Option<Binary>(8),pub label:Text(8)}}
model! {pub struct NarrowTxRecord("typed_mysql_transactions"){pub id:Id,pub payload:Option<Binary>(2),pub label:Text(8)}}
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
pub fn verify(db: &TypedMysql, cargo: bool) {
    let (one, two, three, four) = if cargo {
        (11, 12, 13, 14)
    } else {
        (1, 2, 3, 4)
    };
    for (id, raw) in [(one, vec![0, 255, 128, 0]), (two, vec![])] {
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
    for id in [three, four] {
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
pub fn check(db: &TypedMysql, cargo: bool) {
    let (one, two, three, four) = if cargo {
        (11, 12, 13, 14)
    } else {
        (1, 2, 3, 4)
    };
    db.insert_with_key(insert(one, &[]), TxRecord::id().unwrap())
        .unwrap();
    let mut tx = db.begin().unwrap();
    let change = TxRecord::update(TxRecord::id().unwrap(), &Id::new(one).unwrap())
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
            &Id::new(one).unwrap(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(row.payload, Some(Binary::new(&[0, 255, 128, 0]).unwrap()));
    tx.insert_with_key(insert(two, &[]), TxRecord::id().unwrap())
        .unwrap();
    tx.commit().unwrap();
    verify(db, cargo);
    let mut tx = db.begin().unwrap();
    tx.update_with_key(clear(one), TxRecord::id().unwrap())
        .unwrap()
        .unwrap();
    assert!(tx
        .find(
            TxRecord::table().unwrap(),
            TxRecord::id().unwrap(),
            &Id::new(one).unwrap()
        )
        .unwrap()
        .unwrap()
        .payload
        .is_none());
    tx.insert_with_key(insert(three, &[]), TxRecord::id().unwrap())
        .unwrap();
    tx.rollback().unwrap();
    verify(db, cargo);
    let mut tx = db.begin().unwrap();
    tx.update_with_key(clear(one), TxRecord::id().unwrap())
        .unwrap()
        .unwrap();
    assert!(tx
        .insert_with_key(insert(two, &[]), TxRecord::id().unwrap())
        .is_err());
    assert!(tx
        .find(
            TxRecord::table().unwrap(),
            TxRecord::id().unwrap(),
            &Id::new(one).unwrap()
        )
        .is_err());
    assert!(tx
        .insert_with_key(insert(four, &[]), TxRecord::id().unwrap())
        .is_err());
    assert!(tx.commit().is_err());
    verify(db, cargo);
    {
        let mut tx = db.begin().unwrap();
        tx.update_with_key(clear(one), TxRecord::id().unwrap())
            .unwrap()
            .unwrap();
    }
    verify(db, cargo);
    let mut tx = db.begin().unwrap();
    tx.update_with_key(clear(two), TxRecord::id().unwrap())
        .unwrap()
        .unwrap();
    assert!(tx
        .find(
            NarrowTxRecord::table().unwrap(),
            NarrowTxRecord::id().unwrap(),
            &Id::new(one).unwrap()
        )
        .is_err());
    assert!(tx.commit().is_err());
    verify(db, cargo);
}
