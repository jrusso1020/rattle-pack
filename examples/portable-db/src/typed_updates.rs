use pack_db::*;
model! {pub struct BinaryMutation("typed_mutations"){pub id:Id,pub payload:Option<Binary>(8),pub label:Text(8)}}
model! {pub struct NarrowMutation("typed_mutations"){pub id:Id,pub payload:Option<Binary>(2),pub label:Text(8)}}
pub fn initial() -> Insert<BinaryMutation> {
    BinaryMutation::insert()
        .unwrap()
        .set(BinaryMutation::id().unwrap(), &Id::new(1).unwrap())
        .unwrap()
        .set(
            BinaryMutation::payload().unwrap(),
            &Binary::new(&[0, 255, 128, 0]).unwrap(),
        )
        .unwrap()
        .set(
            BinaryMutation::label().unwrap(),
            &Text::parse(br"\x00ff", 8).unwrap(),
        )
        .unwrap()
}
pub fn verify<F: FnMut(Id) -> Result<Option<BinaryMutation>, String>>(mut find: F) {
    let row = find(Id::new(1).unwrap()).unwrap().unwrap();
    assert_eq!(row.payload, Some(Binary::new(&[0, 255, 128, 0]).unwrap()));
    assert_eq!(row.label, Text::parse(br"\x00ff", 8).unwrap());
}
pub fn check<F, G, H>(mut update: F, mut find: G, mut narrow: H)
where
    F: FnMut(Update<BinaryMutation>) -> Result<Option<BinaryMutation>, String>,
    G: FnMut(Id) -> Result<Option<BinaryMutation>, String>,
    H: FnMut(Update<NarrowMutation>) -> Result<Option<NarrowMutation>, String>,
{
    for raw in [
        Some(vec![]),
        None,
        Some(vec![0, 255, 128, 0]),
        Some(vec![0, 255, 128, 0]),
    ] {
        let change =
            BinaryMutation::update(BinaryMutation::id().unwrap(), &Id::new(1).unwrap()).unwrap();
        let change = match &raw {
            Some(b) => change
                .set(BinaryMutation::payload().unwrap(), &Binary::new(b).unwrap())
                .unwrap(),
            None => change.set_null(BinaryMutation::payload().unwrap()).unwrap(),
        };
        let row = update(change).unwrap().unwrap();
        assert_eq!(row.payload, raw.map(|b| Binary::new(&b).unwrap()));
        assert_eq!(row.label, Text::parse(br"\x00ff", 8).unwrap());
    }
    let missing = BinaryMutation::update(BinaryMutation::id().unwrap(), &Id::new(99).unwrap())
        .unwrap()
        .set_null(BinaryMutation::payload().unwrap())
        .unwrap();
    assert!(update(missing).unwrap().is_none());
    let bad = BinaryMutation::update(BinaryMutation::id().unwrap(), &Id::new(1).unwrap())
        .unwrap()
        .set(BinaryMutation::id().unwrap(), &Id::new(2).unwrap())
        .unwrap();
    assert!(update(bad).is_err());
    let guarded = BinaryMutation::update(BinaryMutation::id().unwrap(), &Id::new(1).unwrap())
        .unwrap()
        .set_null(BinaryMutation::payload().unwrap())
        .unwrap()
        .guard(
            BinaryMutation::label().unwrap(),
            &Text::parse(b"mismatch", 8).unwrap(),
        )
        .unwrap();
    assert!(update(guarded).is_err());
    let bad = NarrowMutation::update(NarrowMutation::id().unwrap(), &Id::new(1).unwrap())
        .unwrap()
        .set(
            NarrowMutation::label().unwrap(),
            &Text::parse(b"changed", 8).unwrap(),
        )
        .unwrap();
    assert!(narrow(bad).is_err());
    verify(&mut find);
}
