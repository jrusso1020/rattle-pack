use pack_db::{model, Binary, Id, Text};
use pack_mysql_client::{Connection, TypedMysql};
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note(Vec<u8>);
impl pack_db::CastValue for Note {
    fn cast_bytes(b: &[u8]) -> Result<Self, pack_db::FieldCode> {
        if b.len() > 8 {
            return Err(pack_db::FieldCode::TooLong);
        }
        if b.contains(&0) || std::str::from_utf8(b).is_err() {
            return Err(pack_db::FieldCode::InvalidText);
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
model! {pub struct BlobRow("typed_blobs"){pub id:Id,pub payload:Option<Binary>(8),pub label:Text(8),pub stamp:Id,pub note:Option<Note>}}
model! {pub struct Wrong("typed_wrong"){pub id:Id,pub payload:Option<Binary>(8)}}
model! {pub struct Decode("typed_decode"){pub id:Id,pub payload:Option<Binary>(2)}}
model! {pub struct NoKey("typed_no_key"){pub id:Id,pub payload:Option<Binary>(8)}}
model! {pub struct TextKey("typed_text_key"){pub id:Id,pub payload:Option<Binary>(8)}}
#[test]
fn explicit_key_defaults_binary_readback_and_rollback() {
    assert!(TypedMysql::open(0).is_err());
    let port = std::env::var("MYSQL_TEST_PORT").unwrap().parse().unwrap();
    let mut c = Connection::open(port).unwrap();
    for sql in ["CREATE TABLE typed_blobs(id BIGINT PRIMARY KEY,payload BLOB,label VARCHAR(8) DEFAULT 'fallback',stamp BIGINT NOT NULL DEFAULT 19,note VARCHAR(8) DEFAULT 'notedef') ENGINE=InnoDB","CREATE TABLE typed_wrong(id BIGINT PRIMARY KEY,payload TEXT DEFAULT ('wrong')) ENGINE=InnoDB","CREATE TABLE typed_decode(id BIGINT PRIMARY KEY,payload BLOB DEFAULT (0x000102)) ENGINE=InnoDB","CREATE TABLE typed_no_key(id BIGINT,payload BLOB) ENGINE=InnoDB"]{c.execute(sql,&[]).unwrap();}
    c.execute(
        "CREATE TABLE typed_text_key(id VARCHAR(32) PRIMARY KEY,payload BLOB) ENGINE=InnoDB",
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
        "typed_wrong",
        "typed_decode",
        "typed_no_key",
        "typed_text_key",
    ] {
        assert_eq!(
            c.scalar(&format!("SELECT COUNT(*) FROM {table}"), &[])
                .unwrap(),
            Some(b"0".to_vec())
        );
    }
    assert_eq!(
        c.scalar("SELECT HEX(payload) FROM typed_blobs WHERE id=1", &[])
            .unwrap(),
        Some(b"00FF8000".to_vec())
    );
    assert_eq!(
        c.scalar(
            "SELECT OCTET_LENGTH(payload) FROM typed_blobs WHERE id=2",
            &[]
        )
        .unwrap(),
        Some(b"0".to_vec())
    );
    assert_eq!(
        c.scalar("SELECT payload FROM typed_blobs WHERE id=3", &[])
            .unwrap(),
        None
    );
    assert!(Binary::new(&vec![0; 4096]).is_err());
}
