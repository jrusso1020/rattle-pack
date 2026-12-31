extern crate pack_sqlite as pack_sqlite_typed;
#[path = "../../../examples/portable-db/src/typed_transactions.rs"]
mod typed_transactions;
#[path = "../../../examples/portable-db/src/typed_updates.rs"]
mod typed_updates;
use pack_db::{model, Database, Id, PageLimit, Text};
model! {pub struct RejectedBlob("blobs") {pub id:Id,pub payload:Option<Binary>(8),pub label:Text(8)}}
use pack_db::{Binary, BindValue, TransportKind, TransportValue};
use pack_sqlite::Connection;
model! {pub struct WrongBlob("wrong_blobs") {pub id:Id,pub payload:Option<Binary>(8)}}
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
    for (id, raw) in [
        (5, Some(vec![0, 255, 128, 0])),
        (6, Some(vec![])),
        (7, None),
    ] {
        let change = RejectedBlob::insert()
            .unwrap()
            .set(RejectedBlob::id().unwrap(), &Id::new(id).unwrap())
            .unwrap()
            .set(
                RejectedBlob::label().unwrap(),
                &Text::parse(br"\x00ff", 8).unwrap(),
            )
            .unwrap();
        let change = match raw {
            Some(ref v) => change
                .set(RejectedBlob::payload().unwrap(), &Binary::new(v).unwrap())
                .unwrap(),
            None => change.set_null(RejectedBlob::payload().unwrap()).unwrap(),
        };
        let model = pack_sqlite::TypedSqlite::open(path.to_str().unwrap())
            .unwrap()
            .insert(change)
            .unwrap();
        assert_eq!(model.id, Id::new(id).unwrap());
        assert_eq!(model.payload, raw.map(|v| Binary::new(&v).unwrap()));
    }
    c.execute("CREATE TABLE wrong_blobs(id INTEGER PRIMARY KEY,payload BLOB DEFAULT 'wrong')")
        .unwrap();
    let wrong = WrongBlob::insert()
        .unwrap()
        .set(WrongBlob::id().unwrap(), &Id::new(1).unwrap())
        .unwrap();
    assert!(db.typed().insert(wrong).is_err());
    assert!(c
        .query("SELECT id FROM wrong_blobs", &[], 1)
        .unwrap()
        .is_empty());
    assert!(Binary::new(&vec![0; 4096]).is_err());
    // Duplicate failure cannot return a previous model or commit partial work.
    let duplicate = RejectedBlob::insert()
        .unwrap()
        .set(RejectedBlob::id().unwrap(), &Id::new(5).unwrap())
        .unwrap()
        .set(
            RejectedBlob::label().unwrap(),
            &Text::parse(b"dup", 8).unwrap(),
        )
        .unwrap();
    assert!(db.typed().insert(duplicate).is_err());
    drop(c);
    let c = Connection::open(path.to_str().unwrap()).unwrap();
    let storage=c.query("SELECT typeof(payload),length(payload),hex(payload),label FROM blobs WHERE id>=5 ORDER BY id",&[],3).unwrap();
    assert_eq!(storage.len(), 3);
    assert_eq!(
        storage[0],
        vec![
            Some(b"blob".to_vec()),
            Some(b"4".to_vec()),
            Some(b"00FF8000".to_vec()),
            Some(br"\x00ff".to_vec())
        ]
    );
    assert_eq!(storage[1][0], Some(b"blob".to_vec()));
    assert_eq!(storage[1][1], Some(b"0".to_vec()));
    assert_eq!(storage[2][0], Some(b"null".to_vec()));
    assert_eq!(storage[2][1], None);
    let reopened = pack_sqlite::TypedSqlite::open(path.to_str().unwrap()).unwrap();
    for (id, expected) in [
        (5, Some(vec![0, 255, 128, 0])),
        (6, Some(vec![])),
        (7, None),
    ] {
        let row = reopened
            .find(
                RejectedBlob::table().unwrap(),
                RejectedBlob::id().unwrap(),
                &Id::new(id).unwrap(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(row.payload, expected.map(|v| Binary::new(&v).unwrap()));
        assert_eq!(row.label, Text::parse(br"\x00ff", 8).unwrap());
    }
    assert!(reopened
        .find(
            RejectedBlob::table().unwrap(),
            pack_db::Column::<RejectedBlob, Id>::mapped("application_key", "id").unwrap(),
            &Id::new(5).unwrap()
        )
        .unwrap()
        .is_some());
    assert!(reopened
        .find(
            RejectedBlob::table().unwrap(),
            RejectedBlob::id().unwrap(),
            &Id::new(99).unwrap()
        )
        .unwrap()
        .is_none());
    assert_eq!(
        reopened
            .find(
                RejectedBlob::table().unwrap(),
                RejectedBlob::label().unwrap(),
                &Text::parse(br"\x00ff", 8).unwrap()
            )
            .err()
            .unwrap(),
        "multiple models for key"
    );
    assert!(reopened
        .find(
            RejectedBlob::table().unwrap(),
            RejectedBlob::payload().unwrap(),
            &Binary::new(&[]).unwrap()
        )
        .is_err());
    c.execute("INSERT INTO wrong_blobs(id,payload) VALUES(2,'not blob')")
        .unwrap();
    assert!(reopened
        .find(
            WrongBlob::table().unwrap(),
            WrongBlob::id().unwrap(),
            &Id::new(2).unwrap()
        )
        .is_err());
    c.execute("CREATE TABLE typed_mutations(id INTEGER PRIMARY KEY,payload BLOB,label TEXT)")
        .unwrap();
    let typed = pack_sqlite::TypedSqlite::open(path.to_str().unwrap()).unwrap();
    typed.insert(typed_updates::initial()).unwrap();
    typed_updates::check(
        |u| typed.update_with_key(u, typed_updates::BinaryMutation::id().unwrap()),
        |id| {
            typed.find(
                typed_updates::BinaryMutation::table().unwrap(),
                typed_updates::BinaryMutation::id().unwrap(),
                &id,
            )
        },
        |u| typed.update_with_key(u, typed_updates::NarrowMutation::id().unwrap()),
    );
    let fresh = pack_sqlite::TypedSqlite::open(path.to_str().unwrap()).unwrap();
    typed_updates::verify(|id| {
        fresh.find(
            typed_updates::BinaryMutation::table().unwrap(),
            typed_updates::BinaryMutation::id().unwrap(),
            &id,
        )
    });
    c.execute(
        "CREATE TRIGGER forbid_typed_update AFTER UPDATE ON typed_mutations BEGIN SELECT 1; END",
    )
    .unwrap();
    let guarded = typed_updates::BinaryMutation::update(
        typed_updates::BinaryMutation::id().unwrap(),
        &Id::new(1).unwrap(),
    )
    .unwrap()
    .set_null(typed_updates::BinaryMutation::payload().unwrap())
    .unwrap();
    assert!(typed
        .update_with_key(guarded, typed_updates::BinaryMutation::id().unwrap())
        .is_err());
    c.execute("DROP TRIGGER forbid_typed_update").unwrap();
    typed_updates::verify(|id| {
        fresh.find(
            typed_updates::BinaryMutation::table().unwrap(),
            typed_updates::BinaryMutation::id().unwrap(),
            &id,
        )
    });
    c.execute("CREATE TABLE typed_transactions(id INTEGER PRIMARY KEY ON CONFLICT ROLLBACK,payload BLOB,label TEXT)")
        .unwrap();
    typed_transactions::check(&typed);
    let mut ended = typed.begin().unwrap();
    let clear = typed_transactions::TxRecord::update(
        typed_transactions::TxRecord::id().unwrap(),
        &Id::new(1).unwrap(),
    )
    .unwrap()
    .set_null(typed_transactions::TxRecord::payload().unwrap())
    .unwrap();
    ended
        .update_with_key(clear, typed_transactions::TxRecord::id().unwrap())
        .unwrap()
        .unwrap();
    let duplicate = typed_transactions::TxRecord::insert()
        .unwrap()
        .set(
            typed_transactions::TxRecord::id().unwrap(),
            &Id::new(2).unwrap(),
        )
        .unwrap();
    assert!(ended.insert(duplicate).is_err());
    ended.rollback().unwrap();

    let reopened = pack_sqlite::TypedSqlite::open(path.to_str().unwrap()).unwrap();
    typed_transactions::verify(&reopened);
    drop(c);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn typed_update_casefold_and_physical_key_admission() {
    let schemas=[
        "CREATE TABLE TyPeD_MuTaTiOnS(id INTEGER PRIMARY KEY,payload BLOB,label TEXT);CREATE TRIGGER mixed_case_after AFTER UPDATE ON TyPeD_MuTaTiOnS BEGIN UPDATE TyPeD_MuTaTiOnS SET label='mutated' WHERE id=NEW.id; END;INSERT INTO TyPeD_MuTaTiOnS VALUES(1,x'00FF8000','original')",
        "CREATE TABLE TyPeD_MuTaTiOnS(id TEXT COLLATE NOCASE PRIMARY KEY,payload BLOB,label TEXT);INSERT INTO TyPeD_MuTaTiOnS VALUES('1',x'00FF8000','original')",
        "CREATE TABLE TyPeD_MuTaTiOnS(id INTEGER,payload BLOB,label TEXT);INSERT INTO TyPeD_MuTaTiOnS VALUES(1,x'00FF8000','first'),(1,x'00FF8000','second')",
        "CREATE TABLE TyPeD_MuTaTiOnS(id INTEGER,part INTEGER,payload BLOB,label TEXT,PRIMARY KEY(id,part));INSERT INTO TyPeD_MuTaTiOnS VALUES(1,1,x'00FF8000','original')",
        "CREATE TABLE TyPeD_MuTaTiOnS(id INTEGER PRIMARY KEY DESC,payload BLOB,label TEXT);INSERT INTO TyPeD_MuTaTiOnS VALUES(1,x'00FF8000','original')",
        "CREATE TABLE TyPeD_MuTaTiOnS(id INT PRIMARY KEY,payload BLOB,label TEXT);INSERT INTO TyPeD_MuTaTiOnS VALUES(1,x'00FF8000','original')",
        "CREATE TABLE TyPeD_MuTaTiOnS(id INTEGER PRIMARY KEY,payload BLOB,label TEXT) WITHOUT ROWID;INSERT INTO TyPeD_MuTaTiOnS VALUES(1,x'00FF8000','original')",
    ];
    for (i, schema) in schemas.iter().enumerate() {
        let path =
            std::env::temp_dir().join(format!("typed-update-policy-{}-{i}.db", std::process::id()));
        let c = Connection::open(path.to_str().unwrap()).unwrap();
        // Connection.execute is one statement; split the fixed bootstrap except the trigger body.
        if i == 0 {
            c.execute(
                "CREATE TABLE TyPeD_MuTaTiOnS(id INTEGER PRIMARY KEY,payload BLOB,label TEXT)",
            )
            .unwrap();
            c.execute("CREATE TRIGGER mixed_case_after AFTER UPDATE ON TyPeD_MuTaTiOnS BEGIN UPDATE TyPeD_MuTaTiOnS SET label='mutated' WHERE id=NEW.id; END").unwrap();
            c.execute("INSERT INTO TyPeD_MuTaTiOnS VALUES(1,x'00FF8000','original')")
                .unwrap();
        } else {
            for sql in schema.split(';') {
                c.execute(sql).unwrap();
            }
        }
        let before = c
            .query(
                "SELECT id,hex(payload),label FROM TyPeD_MuTaTiOnS ORDER BY id",
                &[],
                3,
            )
            .unwrap();
        drop(c);
        let typed = pack_sqlite::TypedSqlite::open(path.to_str().unwrap()).unwrap();
        let change = typed_updates::BinaryMutation::update(
            typed_updates::BinaryMutation::id().unwrap(),
            &Id::new(1).unwrap(),
        )
        .unwrap()
        .set_null(typed_updates::BinaryMutation::payload().unwrap())
        .unwrap();
        let result = typed.update_with_key(change, typed_updates::BinaryMutation::id().unwrap());
        drop(typed);
        let reopened = Connection::open(path.to_str().unwrap()).unwrap();
        assert_eq!(
            reopened
                .query(
                    "SELECT id,hex(payload),label FROM TyPeD_MuTaTiOnS ORDER BY id",
                    &[],
                    3
                )
                .unwrap(),
            before,
            "physical state changed for case {i}"
        );
        assert!(result.is_err(), "schema/trigger admitted for case {i}");
        drop(reopened);
        std::fs::remove_file(path).unwrap();
    }
}
