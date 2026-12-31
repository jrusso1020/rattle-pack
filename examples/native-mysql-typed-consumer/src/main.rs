mod mysql_typed_transactions;
mod typed_updates;
use pack_db::*;
use pack_mysql_native::Mysql;
use pack_mysql_typed::TypedMysql;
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
model! {pub struct ReadWrong("typed_read_wrong"){pub id:Id,pub payload:Option<Binary>(8)}}
model! {pub struct ReadDecode("typed_read_decode"){pub id:Id,pub payload:Option<Binary>(2)}}

fn main() {
    assert!(TypedMysql::open(0).is_err());
    let port = std::env::args().nth(1).unwrap().parse::<u16>().unwrap();
    let mode = std::env::args().nth(2).unwrap();
    assert!(mode == "create" || mode == "verify");
    if mode == "create" {
        let db = TypedMysql::open(port).unwrap();
        mysql_typed_transactions::check(&db, false);
        db.insert_with_key(
            typed_updates::initial(),
            typed_updates::BinaryMutation::id().unwrap(),
        )
        .unwrap();
        typed_updates::check(
            |u| db.update_with_key(u, typed_updates::BinaryMutation::id().unwrap()),
            |id| {
                db.find(
                    typed_updates::BinaryMutation::table().unwrap(),
                    typed_updates::BinaryMutation::id().unwrap(),
                    &id,
                )
            },
            |u| db.update_with_key(u, typed_updates::NarrowMutation::id().unwrap()),
        );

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
            "execute"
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
    }
    let old = Mysql::open(port).unwrap();
    assert_eq!(
        old.select("SELECT id FROM public.typed_blobs ORDER BY id", &[], 3)
            .unwrap(),
        vec![
            vec![Some(b"1".to_vec())],
            vec![Some(b"2".to_vec())],
            vec![Some(b"3".to_vec())]
        ]
    );
    for table in [
        "typed_wrong",
        "typed_decode",
        "typed_no_key",
        "typed_text_key",
    ] {
        assert!(old
            .select(&format!("SELECT id FROM public.{table}"), &[], 1)
            .unwrap()
            .is_empty());
    }

    let typed = TypedMysql::open(port).unwrap();
    for (id, raw) in [
        (1, Some(vec![0, 255, 128, 0])),
        (2, Some(vec![])),
        (3, None),
    ] {
        let row = typed
            .find(
                BlobRow::table().unwrap(),
                BlobRow::id().unwrap(),
                &Id::new(id).unwrap(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(row.id, Id::new(id).unwrap());
        assert_eq!(row.payload, raw.map(|v| Binary::new(&v).unwrap()));
        assert_eq!(row.stamp, Id::new(19).unwrap());
        assert_eq!(
            row.label,
            Text::parse(if id == 1 { br"\x00ff" } else { b"fallback" }, 8).unwrap()
        );
        assert_eq!(
            row.note,
            match id {
                1 => None,
                2 => Some(Note(vec![])),
                _ => Some(Note(b"notedef".to_vec())),
            }
        );
    }
    assert!(typed
        .find(
            BlobRow::table().unwrap(),
            BlobRow::id().unwrap(),
            &Id::new(99).unwrap()
        )
        .unwrap()
        .is_none());
    assert!(typed
        .find(
            NoKey::table().unwrap(),
            NoKey::id().unwrap(),
            &Id::new(99).unwrap()
        )
        .is_err());
    assert!(typed
        .find(
            TextKey::table().unwrap(),
            TextKey::id().unwrap(),
            &Id::new(99).unwrap()
        )
        .is_err());
    assert!(typed
        .find(
            ReadWrong::table().unwrap(),
            ReadWrong::id().unwrap(),
            &Id::new(8).unwrap()
        )
        .is_err());
    assert!(typed
        .find(
            ReadDecode::table().unwrap(),
            ReadDecode::id().unwrap(),
            &Id::new(8).unwrap()
        )
        .is_err());
    typed_updates::verify(|id| {
        typed.find(
            typed_updates::BinaryMutation::table().unwrap(),
            typed_updates::BinaryMutation::id().unwrap(),
            &id,
        )
    });
    mysql_typed_transactions::verify(&typed, false);
}
