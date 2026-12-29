use pack_db::{model, Database, Id, PageLimit, Text};
model! {pub struct RejectedBlob("blobs") {pub id:Id,pub payload:Option<Binary>(8),pub label:Text(8)}}
use pack_db::{Binary, BindValue, TransportKind, TransportValue};
use pack_sqlite::Connection;
#[test]
fn explicit_driver_blob_storage_and_reopen() {
    let path = std::env::temp_dir().join(format!("p9a-driver-{}.db", std::process::id()));
    let c = Connection::open(path.to_str().unwrap()).unwrap();
    c.execute("CREATE TABLE blobs(id INTEGER PRIMARY KEY,payload BLOB,label TEXT)")
        .unwrap();
    for (id, value) in [
        (1, Some(vec![0, 255, 128, 0])),
        (2, Some(vec![])),
        (3, None),
    ] {
        c.typed_query(
            "INSERT INTO blobs VALUES(?1,?2,?3)",
            &[
                TransportValue::Text(Some(id.to_string().into_bytes())),
                TransportValue::Binary(value),
                TransportValue::Text(Some(br"\x00ff".to_vec())),
            ],
            &[],
            0,
        )
        .unwrap();
    }
    c.execute("BEGIN").unwrap();
    c.typed_query(
        "INSERT INTO blobs VALUES(4,?1,'rollback')",
        &[TransportValue::Binary(Some(vec![255]))],
        &[],
        0,
    )
    .unwrap();
    c.execute("ROLLBACK").unwrap();
    drop(c);
    let c = Connection::open(path.to_str().unwrap()).unwrap();
    let rows = c
        .typed_query(
            "SELECT payload,label FROM blobs ORDER BY id",
            &[],
            &[TransportKind::Binary, TransportKind::Text],
            3,
        )
        .unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(
        rows[0],
        vec![
            Some(Binary::new(&[0, 255, 128, 0]).unwrap().to_bind_bytes()),
            Some(br"\x00ff".to_vec())
        ]
    );
    assert_eq!(rows[1][0], Some(br"\x".to_vec()));
    assert_eq!(rows[2][0], None);
    let storage = c
        .query(
            "SELECT typeof(payload),length(payload),hex(payload) FROM blobs ORDER BY id",
            &[],
            3,
        )
        .unwrap();
    assert_eq!(storage.len(), 3);
    assert_eq!(
        storage[0],
        vec![
            Some(b"blob".to_vec()),
            Some(b"4".to_vec()),
            Some(b"00FF8000".to_vec())
        ]
    );
    assert_eq!(
        storage[1],
        vec![Some(b"blob".to_vec()), Some(b"0".to_vec()), Some(vec![])]
    );
    assert_eq!(storage[2], vec![Some(b"null".to_vec()), None, Some(vec![])]);
    assert!(c
        .typed_query("SELECT label FROM blobs", &[], &[TransportKind::Binary], 3)
        .is_err());
    let db = pack_sqlite::Sqlite::open(path.to_str().unwrap()).unwrap();
    assert!(matches!(
        db.all(RejectedBlob::select(PageLimit::new(3).unwrap()).unwrap()),
        Err(pack_db::FetchError::Build(
            pack_db::BuildError::UnsupportedDialect
        ))
    ));
    let change = RejectedBlob::insert()
        .unwrap()
        .set(RejectedBlob::id().unwrap(), &Id::new(5).unwrap())
        .unwrap()
        .set(
            RejectedBlob::payload().unwrap(),
            &Binary::new(&[0]).unwrap(),
        )
        .unwrap()
        .set(
            RejectedBlob::label().unwrap(),
            &Text::parse(b"blocked", 8).unwrap(),
        )
        .unwrap();
    assert!(matches!(
        db.insert(change),
        Err(pack_db::TransactionError::Operation(
            pack_db::WriteError::Build(pack_db::BuildError::UnsupportedDialect)
        ))
    ));
    assert_eq!(c.query("SELECT id FROM blobs", &[], 3).unwrap().len(), 3);
    drop(c);
    std::fs::remove_file(path).unwrap();
}
