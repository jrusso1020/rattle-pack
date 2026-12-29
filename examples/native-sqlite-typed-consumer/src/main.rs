use pack_db::{model,Id,Text,Binary};
use pack_sqlite_typed::TypedSqlite;
use pack_sqlite::Sqlite;
use pack_db::{Database,PageLimit};
model!{pub struct Ordinary("ordinary"){pub id:Id}}
model!{pub struct RejectedBlob("blobs"){pub id:Id,pub payload:Option<Binary>(8),pub label:Text(8)}}
model!{pub struct WrongBlob("wrong_blobs"){pub id:Id,pub payload:Option<Binary>(8)}}
fn main(){let path=std::env::args().nth(1).unwrap();
    let mode=std::env::args().nth(2).unwrap();
    let legacy=Sqlite::open(path.clone()).unwrap();
    let rows=legacy.all(Ordinary::select(PageLimit::new(1).unwrap()).unwrap()).unwrap();
    assert_eq!(rows.len(),1);assert_eq!(rows[0].id,Id::new(17).unwrap());
    assert!(mode=="create"||mode=="verify");
    if mode=="verify" {return;}
    let db=TypedSqlite::open(path).unwrap();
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
}
