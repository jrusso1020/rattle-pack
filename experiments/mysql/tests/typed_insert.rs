extern crate pack_mysql_client as pack_mysql_typed;
#[path = "../../../examples/portable-db/src/mysql_typed_transactions.rs"]
mod mysql_typed_transactions;
#[path = "../../../examples/portable-db/src/typed_updates.rs"]
mod typed_updates;
use pack_db::{model, Binary, Id, Text};
use pack_mysql_client::{Connection, TypedMysql};
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note(Vec<u8>);
type DecodePause = (std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>);
static DECODE_PAUSE: std::sync::Mutex<Option<DecodePause>> = std::sync::Mutex::new(None);
impl pack_db::CastValue for Note {
    fn cast_bytes(b: &[u8]) -> Result<Self, pack_db::FieldCode> {
        if b.len() > 8 {
            return Err(pack_db::FieldCode::TooLong);
        }
        if b.contains(&0) || std::str::from_utf8(b).is_err() {
            return Err(pack_db::FieldCode::InvalidText);
        }
        if let Some((entered, release)) = DECODE_PAUSE.lock().unwrap().take() {
            entered.send(()).unwrap();
            release
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap();
        }
        Ok(Self(b.to_vec()))
    }
}
impl pack_db::BindValue for Note {
    fn to_bind_bytes(&self) -> Vec<u8> {
        self.0.clone()
    }
}
impl pack_db::CustomField for Note {}
model! {pub struct BlobRow("cargo_typed_blobs"){pub id:Id,pub payload:Option<Binary>(8),pub label:Text(8),pub stamp:Id,pub note:Option<Note>}}
model! {pub struct Wrong("cargo_typed_wrong"){pub id:Id,pub payload:Option<Binary>(8)}}
model! {pub struct Decode("cargo_typed_decode"){pub id:Id,pub payload:Option<Binary>(2)}}
model! {pub struct NoKey("cargo_typed_no_key"){pub id:Id,pub payload:Option<Binary>(8)}}
model! {pub struct TextKey("cargo_typed_text_key"){pub id:Id,pub payload:Option<Binary>(8)}}
model! {pub struct ReadWrong("cargo_typed_read_wrong"){pub id:Id,pub payload:Option<Binary>(8)}}
model! {pub struct ReadDecode("cargo_typed_read_decode"){pub id:Id,pub payload:Option<Binary>(2)}}
#[test]
fn explicit_key_defaults_binary_readback_and_rollback() {
    assert!(TypedMysql::open(0).is_err());
    let port = std::env::var("MYSQL_TEST_PORT").unwrap().parse().unwrap();
    let mut c = Connection::open(port).unwrap();
    for sql in ["CREATE TABLE cargo_typed_blobs(id BIGINT PRIMARY KEY,payload BLOB,label VARCHAR(8) DEFAULT 'fallback',stamp BIGINT NOT NULL DEFAULT 19,note VARCHAR(8) DEFAULT 'notedef') ENGINE=InnoDB","CREATE TABLE cargo_typed_wrong(id BIGINT PRIMARY KEY,payload TEXT DEFAULT ('wrong')) ENGINE=InnoDB","CREATE TABLE cargo_typed_decode(id BIGINT PRIMARY KEY,payload BLOB DEFAULT (0x000102)) ENGINE=InnoDB","CREATE TABLE cargo_typed_no_key(id BIGINT,payload BLOB) ENGINE=InnoDB"]{c.execute(sql,&[]).unwrap();}
    c.execute(
        "CREATE TABLE cargo_typed_text_key(id VARCHAR(32) PRIMARY KEY,payload BLOB) ENGINE=InnoDB",
        &[],
    )
    .unwrap();
    let db = TypedMysql::open(port).unwrap();
    for (id, raw) in [
        (1, Some(vec![0, 255, 128, 0])),
        (2, Some(vec![])),
        (3, None),
    ] {
        let change = BlobRow::insert()
            .unwrap()
            .set(BlobRow::id().unwrap(), &Id::new(id).unwrap())
            .unwrap();
        let change = match raw {
            Some(ref b) => change
                .set(BlobRow::payload().unwrap(), &Binary::new(b).unwrap())
                .unwrap(),
            None => change.set_null(BlobRow::payload().unwrap()).unwrap(),
        };
        let change = if id == 1 {
            change
                .set(
                    BlobRow::label().unwrap(),
                    &Text::parse(br"\x00ff", 8).unwrap(),
                )
                .unwrap()
        } else {
            change
        };
        let change = match id {
            1 => change.set_null(BlobRow::note().unwrap()).unwrap(),
            2 => change.set(BlobRow::note().unwrap(), &Note(vec![])).unwrap(),
            _ => change,
        };
        let row = db.insert_with_key(change, BlobRow::id().unwrap()).unwrap();
        assert_eq!(row.id, Id::new(id).unwrap());
        assert_eq!(row.payload, raw.map(|b| Binary::new(&b).unwrap()));
        assert_eq!(
            row.note,
            match id {
                1 => None,
                2 => Some(Note(vec![])),
                _ => Some(Note(b"notedef".to_vec())),
            }
        );
        assert_eq!(row.stamp, Id::new(19).unwrap());
        assert_eq!(
            row.label,
            Text::parse(if id == 1 { br"\x00ff" } else { b"fallback" }, 8).unwrap()
        );
    }
    let change = BlobRow::insert()
        .unwrap()
        .set(BlobRow::id().unwrap(), &Id::new(1).unwrap())
        .unwrap();
    assert_eq!(
        db.insert_with_key(change, BlobRow::id().unwrap())
            .err()
            .unwrap(),
        "Execute"
    );
    let change = Wrong::insert()
        .unwrap()
        .set(Wrong::id().unwrap(), &Id::new(7).unwrap())
        .unwrap();
    assert!(db.insert_with_key(change, Wrong::id().unwrap()).is_err());
    let change = Decode::insert()
        .unwrap()
        .set(Decode::id().unwrap(), &Id::new(7).unwrap())
        .unwrap();
    assert!(db.insert_with_key(change, Decode::id().unwrap()).is_err());
    let change = NoKey::insert()
        .unwrap()
        .set(NoKey::id().unwrap(), &Id::new(7).unwrap())
        .unwrap();
    assert_eq!(
        db.insert_with_key(change, NoKey::id().unwrap())
            .err()
            .unwrap(),
        "single-column id primary key required"
    );
    let bad = TextKey::insert()
        .unwrap()
        .set(TextKey::id().unwrap(), &Id::new(7).unwrap())
        .unwrap();
    assert_eq!(
        db.insert_with_key(bad, TextKey::id().unwrap())
            .err()
            .unwrap(),
        "signed BIGINT id column required"
    );
    drop(c);
    let mut c = Connection::open(port).unwrap();
    for table in [
        "cargo_typed_wrong",
        "cargo_typed_decode",
        "cargo_typed_no_key",
        "cargo_typed_text_key",
    ] {
        assert_eq!(
            c.scalar(&format!("SELECT COUNT(*) FROM {table}"), &[])
                .unwrap(),
            Some(b"0".to_vec())
        );
    }
    assert_eq!(
        c.scalar("SELECT HEX(payload) FROM cargo_typed_blobs WHERE id=1", &[])
            .unwrap(),
        Some(b"00FF8000".to_vec())
    );
    assert_eq!(
        c.scalar(
            "SELECT OCTET_LENGTH(payload) FROM cargo_typed_blobs WHERE id=2",
            &[]
        )
        .unwrap(),
        Some(b"0".to_vec())
    );
    assert_eq!(
        c.scalar("SELECT payload FROM cargo_typed_blobs WHERE id=3", &[])
            .unwrap(),
        None
    );
    let reopened = TypedMysql::open(port).unwrap();
    for (id, raw) in [
        (1, Some(vec![0, 255, 128, 0])),
        (2, Some(vec![])),
        (3, None),
    ] {
        let row = reopened
            .find(
                BlobRow::table().unwrap(),
                BlobRow::id().unwrap(),
                &Id::new(id).unwrap(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(row.id, Id::new(id).unwrap());
        assert_eq!(row.payload, raw.map(|b| Binary::new(&b).unwrap()));
        assert_eq!(
            row.label,
            Text::parse(if id == 1 { br"\x00ff" } else { b"fallback" }, 8).unwrap()
        );
        assert_eq!(row.stamp, Id::new(19).unwrap());
        assert_eq!(
            row.note,
            match id {
                1 => None,
                2 => Some(Note(vec![])),
                _ => Some(Note(b"notedef".to_vec())),
            }
        );
    }
    assert!(reopened
        .find(
            BlobRow::table().unwrap(),
            BlobRow::id().unwrap(),
            &Id::new(99).unwrap()
        )
        .unwrap()
        .is_none());
    assert_eq!(
        reopened
            .find(
                NoKey::table().unwrap(),
                NoKey::id().unwrap(),
                &Id::new(99).unwrap()
            )
            .err()
            .unwrap(),
        "single-column id primary key required"
    );
    assert_eq!(
        reopened
            .find(
                TextKey::table().unwrap(),
                TextKey::id().unwrap(),
                &Id::new(99).unwrap()
            )
            .err()
            .unwrap(),
        "signed BIGINT id column required"
    );
    c.execute(
        "CREATE TABLE cargo_typed_read_wrong(id BIGINT PRIMARY KEY,payload TEXT) ENGINE=InnoDB",
        &[],
    )
    .unwrap();
    c.execute(
        "CREATE TABLE cargo_typed_read_decode(id BIGINT PRIMARY KEY,payload BLOB) ENGINE=InnoDB",
        &[],
    )
    .unwrap();
    c.execute(
        "INSERT INTO cargo_typed_read_wrong VALUES(?,?)",
        &[Some(b"8".as_slice()), Some(b"wrong".as_slice())],
    )
    .unwrap();
    c.execute_raw(
        "INSERT INTO cargo_typed_read_decode VALUES(?,?)",
        &[
            pack_mysql_client::raw_blob::RawParam::Text(Some(b"8".to_vec())),
            pack_mysql_client::raw_blob::RawParam::Blob(Some(vec![0, 1, 2])),
        ],
    )
    .unwrap();
    assert!(reopened
        .find(
            ReadWrong::table().unwrap(),
            ReadWrong::id().unwrap(),
            &Id::new(8).unwrap()
        )
        .is_err());
    assert!(reopened
        .find(
            ReadDecode::table().unwrap(),
            ReadDecode::id().unwrap(),
            &Id::new(8).unwrap()
        )
        .is_err());
    // Pause the public model decoder, not production SQL execution. The owned
    // row lock must survive through decode and release when find returns.
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    *DECODE_PAUSE.lock().unwrap() = Some((entered_tx, release_rx));
    let reader = std::thread::spawn(move || {
        TypedMysql::open(port).unwrap().find(
            BlobRow::table().unwrap(),
            BlobRow::id().unwrap(),
            &Id::new(2).unwrap(),
        )
    });
    entered_rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .unwrap();
    let mut writer = Connection::open(port).unwrap();
    writer
        .execute("SET SESSION innodb_lock_wait_timeout=1", &[])
        .unwrap();
    let blocked = writer.execute(
        "UPDATE cargo_typed_blobs SET stamp=20 WHERE id=?",
        &[Some(b"2".as_slice())],
    );
    release_tx.send(()).unwrap();
    let locked_row = reader.join().unwrap().unwrap().unwrap();
    assert_eq!(locked_row.stamp, Id::new(19).unwrap());
    assert_eq!(blocked.err(), Some(pack_mysql_client::Error::Execute));
    writer
        .execute(
            "UPDATE cargo_typed_blobs SET stamp=20 WHERE id=?",
            &[Some(b"2".as_slice())],
        )
        .unwrap();
    assert_eq!(
        reopened
            .find(
                BlobRow::table().unwrap(),
                BlobRow::id().unwrap(),
                &Id::new(2).unwrap()
            )
            .unwrap()
            .unwrap()
            .stamp,
        Id::new(20).unwrap()
    );
    writer
        .execute(
            "UPDATE cargo_typed_blobs SET stamp=19 WHERE id=?",
            &[Some(b"2".as_slice())],
        )
        .unwrap();
    assert!(Binary::new(&vec![0; 4096]).is_err());
    c.execute("CREATE TABLE IF NOT EXISTS typed_mutations(id BIGINT PRIMARY KEY,payload BLOB,label VARCHAR(8)) ENGINE=InnoDB",&[]).unwrap();
    if c.rows("SELECT id FROM typed_mutations", &[], 2)
        .unwrap()
        .is_empty()
    {
        reopened
            .insert_with_key(
                typed_updates::initial(),
                typed_updates::BinaryMutation::id().unwrap(),
            )
            .unwrap();
    } else {
        typed_updates::verify(|id| {
            reopened.find(
                typed_updates::BinaryMutation::table().unwrap(),
                typed_updates::BinaryMutation::id().unwrap(),
                &id,
            )
        });
    }
    typed_updates::check(
        |u| reopened.update_with_key(u, typed_updates::BinaryMutation::id().unwrap()),
        |id| {
            reopened.find(
                typed_updates::BinaryMutation::table().unwrap(),
                typed_updates::BinaryMutation::id().unwrap(),
                &id,
            )
        },
        |u| reopened.update_with_key(u, typed_updates::NarrowMutation::id().unwrap()),
    );
    let fresh = TypedMysql::open(port).unwrap();
    typed_updates::verify(|id| {
        fresh.find(
            typed_updates::BinaryMutation::table().unwrap(),
            typed_updates::BinaryMutation::id().unwrap(),
            &id,
        )
    });
    c.execute("CREATE TABLE IF NOT EXISTS typed_mysql_transactions(id BIGINT PRIMARY KEY,payload BLOB,label VARCHAR(8)) ENGINE=InnoDB",&[]).unwrap();
    mysql_typed_transactions::check(&reopened, true);
    let final_db = TypedMysql::open(port).unwrap();
    mysql_typed_transactions::verify(&final_db, true);
}
