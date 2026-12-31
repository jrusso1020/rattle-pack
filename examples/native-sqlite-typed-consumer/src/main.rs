mod association_children;
mod association_joins;
mod typed_transactions;
mod typed_updates;
use pack_db::{model, Binary, Id, Text};
use pack_db::{Database, PageLimit};
use pack_sqlite::Sqlite;
use pack_sqlite_typed::TypedSqlite;
model! {pub struct Ordinary("ordinary"){pub id:Id}}
model! {pub struct RejectedBlob("blobs"){pub id:Id,pub payload:Option<Binary>(8),pub label:Text(8)}}
model! {pub struct WrongBlob("wrong_blobs"){pub id:Id,pub payload:Option<Binary>(8)}}
fn main() {
    let path = std::env::args().nth(1).unwrap();
    let mode = std::env::args().nth(2).unwrap();
    let legacy = Sqlite::open(path.clone()).unwrap();
    let rows = legacy
        .all(Ordinary::select(PageLimit::new(1).unwrap()).unwrap())
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, Id::new(17).unwrap());
    if mode == "reject-update" {
        let typed = TypedSqlite::open(path.clone()).unwrap();
        let change = typed_updates::BinaryMutation::update(
            typed_updates::BinaryMutation::id().unwrap(),
            &Id::new(1).unwrap(),
        )
        .unwrap()
        .set(
            typed_updates::BinaryMutation::payload().unwrap(),
            &Binary::new(&[]).unwrap(),
        )
        .unwrap();
        assert!(typed
            .update_with_key(change, typed_updates::BinaryMutation::id().unwrap())
            .is_err());
        return;
    }
    assert!(mode == "create" || mode == "verify");
    association_joins::check(&legacy).unwrap();
    association_children::check(&legacy).unwrap();
    let typed = TypedSqlite::open(path.clone()).unwrap();
    if mode == "verify" {
        for (id, expected) in [
            (5, Some(vec![0, 255, 128, 0])),
            (6, Some(vec![])),
            (7, None),
        ] {
            let row = typed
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
        assert!(typed
            .find(
                RejectedBlob::table().unwrap(),
                RejectedBlob::id().unwrap(),
                &Id::new(99).unwrap()
            )
            .unwrap()
            .is_none());
        assert_eq!(
            typed
                .find(
                    RejectedBlob::table().unwrap(),
                    RejectedBlob::label().unwrap(),
                    &Text::parse(&[92, 120, 48, 48, 102, 102], 8).unwrap()
                )
                .err()
                .unwrap(),
            "multiple models for key"
        );
        assert!(typed
            .find(
                WrongBlob::table().unwrap(),
                WrongBlob::id().unwrap(),
                &Id::new(2).unwrap()
            )
            .is_err());
        assert!(typed
            .find(
                RejectedBlob::table().unwrap(),
                pack_db::Column::<RejectedBlob, Id>::mapped("application_key", "id").unwrap(),
                &Id::new(5).unwrap()
            )
            .unwrap()
            .is_some());
        assert!(typed
            .find(
                RejectedBlob::table().unwrap(),
                RejectedBlob::payload().unwrap(),
                &Binary::new(&[]).unwrap()
            )
            .is_err());
        typed_updates::verify(|id| {
            typed.find(
                typed_updates::BinaryMutation::table().unwrap(),
                typed_updates::BinaryMutation::id().unwrap(),
                &id,
            )
        });
        typed_transactions::verify(&typed);
        return;
    }
    let db = TypedSqlite::open(path).unwrap();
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
        let model = db.insert(change).unwrap();
        assert_eq!(model.id, Id::new(id).unwrap());
        assert_eq!(model.payload, raw.map(|v| Binary::new(&v).unwrap()));
    }
    let wrong = WrongBlob::insert()
        .unwrap()
        .set(WrongBlob::id().unwrap(), &Id::new(1).unwrap())
        .unwrap();
    assert!(db.insert(wrong).is_err());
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
    assert!(db.insert(duplicate).is_err());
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
    typed_transactions::check(&typed);
}
