use pack_db::{model, Database, Id, PageLimit, Session, TransactionError, WriteSession};
use pack_mysql_client::{Connection, Error, Mysql};
model! { pub struct Item("adapter_items"){pub id:Id,pub value:Id} keys { pub identity(id); } }
fn portable<D: Database>(db: &D)
where
    D::Tx: WriteSession,
    D::Error: std::fmt::Debug,
{
    let id = Id::new(7).unwrap();
    let value = Id::new(11).unwrap();
    let row = db
        .insert(
            Item::insert()
                .unwrap()
                .set(Item::id().unwrap(), &id)
                .unwrap()
                .set(Item::value().unwrap(), &value)
                .unwrap(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(row.value, value);
    for _ in 0..2 {
        // Includes a no-op UPDATE; MySQL changed-row counts are not matched-row counts.
        let row = db
            .update(
                Item::update(Item::id().unwrap(), &id)
                    .unwrap()
                    .set(Item::value().unwrap(), &Id::new(13).unwrap())
                    .unwrap(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(row.value, Id::new(13).unwrap());
    }
    let rows = db
        .all(Item::select(PageLimit::new(8).unwrap()).unwrap())
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].value, Id::new(13).unwrap());
    let rollback = db.transaction(|tx| {
        tx.update(
            Item::update(Item::id().unwrap(), &id)
                .unwrap()
                .set(Item::value().unwrap(), &Id::new(17).unwrap())
                .unwrap(),
        )
        .unwrap();
        Err::<(), _>("synthetic rollback")
    });
    assert!(matches!(
        rollback,
        Err(TransactionError::Operation("synthetic rollback"))
    ));
    let rows = db
        .all(Item::select(PageLimit::new(8).unwrap()).unwrap())
        .unwrap();
    assert_eq!(rows[0].value, Id::new(13).unwrap());
    let removed = db
        .delete(Item::delete(Item::id().unwrap(), &id).unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(removed.id, id);
    assert!(db
        .all(Item::select(PageLimit::new(8).unwrap()).unwrap())
        .unwrap()
        .is_empty());
    db.insert(
        Item::insert()
            .unwrap()
            .set(Item::id().unwrap(), &id)
            .unwrap()
            .set(Item::value().unwrap(), &value)
            .unwrap(),
    )
    .unwrap();
}
#[test]
fn shared_typed_crud_transaction_reopen_and_explicit_limits() {
    let port = std::env::var("MYSQL_TEST_PORT").unwrap().parse().unwrap();
    let mut admin = Connection::open(port).unwrap();
    admin
        .execute(
            "CREATE TABLE adapter_items(id BIGINT PRIMARY KEY,value BIGINT NOT NULL) ENGINE=InnoDB",
            &[],
        )
        .unwrap();
    {
        let db = Mysql::open(port).unwrap();
        portable(&db);
    }
    let db = Mysql::open(port).unwrap();
    let rows = db
        .all(Item::select(PageLimit::new(8).unwrap()).unwrap())
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, Id::new(7).unwrap());
    assert_eq!(rows[0].value, Id::new(11).unwrap());
    let mut tx = db.begin().unwrap();
    let missing_key = Item::insert()
        .unwrap()
        .set(Item::value().unwrap(), &Id::new(23).unwrap())
        .unwrap();
    assert!(tx.insert(missing_key).is_err());
    assert_eq!(tx.commit(), Err(Error::Unusable));
    let mut tx = db.begin().unwrap();
    assert_eq!(
        tx.query("CREATE TABLE unexpected(id INT)", &[], 0),
        Err(Error::Unsupported)
    );
    assert_eq!(tx.commit(), Err(Error::Unusable));
    assert!(db
        .all(
            Item::identity()
                .unwrap()
                .select(Id::new(7).unwrap())
                .unwrap()
        )
        .is_ok());
    admin.execute("DROP TABLE adapter_items", &[]).unwrap();
    admin
        .execute(
            "CREATE TABLE adapter_items(id BIGINT,value BIGINT NOT NULL) ENGINE=InnoDB",
            &[],
        )
        .unwrap();
    admin
        .execute("INSERT INTO adapter_items VALUES(7,11),(7,11)", &[])
        .unwrap();
    let mut tx = db.begin().unwrap();
    assert!(tx
        .update(
            Item::update(Item::id().unwrap(), &Id::new(7).unwrap())
                .unwrap()
                .set(Item::value().unwrap(), &Id::new(29).unwrap())
                .unwrap()
        )
        .is_err());
    assert_eq!(tx.commit(), Err(Error::Unusable));
    assert_eq!(
        admin
            .scalar("SELECT CAST(SUM(value) AS CHAR) FROM adapter_items", &[])
            .unwrap(),
        Some(b"22".to_vec())
    );
    admin.execute("DROP TABLE adapter_items", &[]).unwrap();
}

#[test]
fn ordinary_exists_is_nonlocking_and_keeps_its_repeatable_read_snapshot() {
    model! { pub struct Snapshot("exists_snapshot") { pub id: Id } }
    let port = std::env::var("MYSQL_TEST_PORT").unwrap().parse().unwrap();
    let mut setup = Connection::open(port).unwrap();
    assert_eq!(
        setup.scalar("SELECT @@transaction_isolation", &[]).unwrap(),
        Some(b"REPEATABLE-READ".to_vec())
    );
    setup
        .execute(
            "CREATE TABLE exists_snapshot(id BIGINT PRIMARY KEY) ENGINE=InnoDB",
            &[],
        )
        .unwrap();
    setup
        .execute("INSERT INTO exists_snapshot VALUES(1)", &[])
        .unwrap();
    let db = Mysql::open(port).unwrap();
    let query = || {
        let mut query = Snapshot::select(PageLimit::new(2).unwrap()).unwrap();
        query
            .eq(&Snapshot::id().unwrap(), &Id::new(1).unwrap())
            .unwrap();
        query
    };
    let mut pending = db.begin().unwrap();
    assert!(pending.exists(query()).unwrap());
    let mut peer = Connection::open(port).unwrap();
    // A regression that takes a row lock fails in one second, rather than hangs.
    peer.execute("SET SESSION innodb_lock_wait_timeout = 1", &[])
        .unwrap();
    peer.execute("DELETE FROM exists_snapshot WHERE id=1", &[])
        .unwrap();
    assert!(
        pending.exists(query()).unwrap(),
        "ordinary exists must retain its snapshot"
    );
    pending.rollback().unwrap();
    assert!(
        !db.exists(query()).unwrap(),
        "a fresh read must see the committed deletion"
    );
    setup.execute("DROP TABLE exists_snapshot", &[]).unwrap();
}
