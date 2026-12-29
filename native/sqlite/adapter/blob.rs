use super::adapter::Sqlite;
use crate::pack_db::{model, Binary, Database, Id, PageLimit, Session, Text, WriteSession};
model! {pub struct StoredBlob("p9_blobs") {pub id:Id,pub payload:Option<Binary>(32),pub label:Text(16)}}
model! {pub struct LegacyBlobRow("p9_blobs") {pub id:Id,pub label:Text(16)}}
pub fn check() {
    let path = std::env::temp_dir().join(format!("p9-blobs-{}.db", std::process::id()));
    let db = Sqlite::open(path.to_str().unwrap()).unwrap();
    let mut tx = db.begin().unwrap();
    tx.query(
        "CREATE TABLE public.p9_blobs(id INTEGER PRIMARY KEY,payload BLOB,label TEXT NOT NULL)",
        &[],
        0,
    )
    .unwrap();
    tx.commit().unwrap();
    let label = Text::parse(br"\x00ff", 16).unwrap();
    for (id, raw) in [
        (1, Some(vec![0, 255, 128, 0])),
        (2, Some(vec![])),
        (3, None),
    ] {
        let mut change = StoredBlob::insert()
            .unwrap()
            .set(StoredBlob::id().unwrap(), &Id::new(id).unwrap())
            .unwrap()
            .set(StoredBlob::label().unwrap(), &label)
            .unwrap();
        change = match raw {
            Some(ref bytes) => change
                .set(StoredBlob::payload().unwrap(), &Binary::new(bytes).unwrap())
                .unwrap(),
            None => change.set_null(StoredBlob::payload().unwrap()).unwrap(),
        };
        let row = db.insert(change).unwrap().unwrap();
        assert_eq!(row.payload.as_ref().map(|b| b.as_bytes()), raw.as_deref());
    }
    let mut filtered = StoredBlob::select(PageLimit::new(3).unwrap()).unwrap();
    filtered
        .filter(
            StoredBlob::payload()
                .unwrap()
                .eq(&Binary::new(&[0, 255, 128, 0]).unwrap()),
        )
        .unwrap();
    assert_eq!(db.all(filtered).unwrap().len(), 1);
    let mut tx = db.begin().unwrap();
    tx.insert(
        StoredBlob::insert()
            .unwrap()
            .set(StoredBlob::id().unwrap(), &Id::new(4).unwrap())
            .unwrap()
            .set(
                StoredBlob::payload().unwrap(),
                &Binary::new(&[255]).unwrap(),
            )
            .unwrap()
            .set(StoredBlob::label().unwrap(), &label)
            .unwrap(),
    )
    .unwrap();
    tx.rollback().unwrap();
    drop(db);
    let db = Sqlite::open(path.to_str().unwrap()).unwrap();
    let mut tx = db.begin().unwrap();
    let rows = tx
        .query(
            "SELECT typeof(payload),length(payload),hex(payload) FROM public.p9_blobs ORDER BY id",
            &[],
            3,
        )
        .unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(
        rows[0],
        vec![
            Some(b"blob".to_vec()),
            Some(b"4".to_vec()),
            Some(b"00FF8000".to_vec())
        ]
    );
    assert_eq!(
        rows[1],
        vec![Some(b"blob".to_vec()), Some(b"0".to_vec()), Some(vec![])]
    );
    assert_eq!(rows[2], vec![Some(b"null".to_vec()), None, Some(vec![])]);
    tx.rollback().unwrap();
    let mut ids = LegacyBlobRow::select(PageLimit::new(3).unwrap()).unwrap();
    ids.order_by(&LegacyBlobRow::id().unwrap(), crate::pack_db::Order::Asc)
        .unwrap();
    let legacy: crate::pack_db::Preload<LegacyBlobRow, ()> = ids.into();
    let loaded = db.all(legacy).unwrap();
    let ids = loaded.iter().map(|row| row.id).collect::<Vec<_>>();
    assert_eq!(
        ids,
        vec![
            Id::new(1).unwrap(),
            Id::new(2).unwrap(),
            Id::new(3).unwrap()
        ]
    );
    let mut query = StoredBlob::select(PageLimit::new(4).unwrap()).unwrap();
    query
        .order_by(&StoredBlob::id().unwrap(), crate::pack_db::Order::Asc)
        .unwrap();
    let rows = db.all(query).unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(
        rows[0].payload.as_ref().unwrap().as_bytes(),
        &[0, 255, 128, 0]
    );
    assert_eq!(rows[1].payload.as_ref().unwrap().as_bytes(), &[]);
    assert!(rows[2].payload.is_none());
    assert!(rows.iter().all(|r| r.label == label));
    let mut tx = db.begin().unwrap();
    tx.query(
        "INSERT INTO public.p9_blobs VALUES(5,'not a blob','text')",
        &[],
        0,
    )
    .unwrap();
    assert!(tx
        .all(StoredBlob::select(PageLimit::new(5).unwrap()).unwrap())
        .is_err());
    assert!(tx.commit().is_err());
    assert_eq!(
        db.all(StoredBlob::select(PageLimit::new(5).unwrap()).unwrap())
            .unwrap()
            .len(),
        3
    );
    std::fs::remove_file(path).unwrap();
}
