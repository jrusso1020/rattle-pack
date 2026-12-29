use pack_db::{
    model, BindValue, CastValue, CustomField, Database, Date, FieldCode, Id, Order, PageLimit,
    Session, Time, WriteSession,
};
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScalarText(Vec<u8>);
impl CastValue for ScalarText {
    fn cast_bytes(bytes: &[u8]) -> Result<Self, FieldCode> {
        if bytes.len() > 64 {
            return Err(FieldCode::TooLong);
        }
        if bytes.contains(&0) || std::str::from_utf8(bytes).is_err() {
            return Err(FieldCode::InvalidText);
        }
        Ok(Self(bytes.to_vec()))
    }
}
impl BindValue for ScalarText {
    fn to_bind_bytes(&self) -> Vec<u8> {
        self.0.clone()
    }
}
impl CustomField for ScalarText {}
fn text(bytes: &[u8]) -> ScalarText {
    ScalarText::cast_bytes(bytes).unwrap()
}
fn error(e: impl std::fmt::Debug) -> String {
    format!("{e:?}")
}
fn wall_clock(value: &Time) -> Result<(), FieldCode> {
    if value.hour() < 24 {
        Ok(())
    } else {
        Err(FieldCode::InvalidValue)
    }
}
model! { pub struct Scalar("portable_scalars") { pub id: Id, pub due: Option<Date>, #[validate(wall_clock)] pub clock_time: Option<Time>, pub flag: Option<bool>, pub note: Option<ScalarText>, pub label: ScalarText, #[lock_version] pub version: Id } }
fn rows<D: Database>(db: &D) -> Result<Vec<Scalar>, String>
where
    D::Error: std::fmt::Debug,
{
    let mut q = Scalar::select(PageLimit::new(5).unwrap()).map_err(error)?;
    q.order_by(&Scalar::id().map_err(error)?, Order::Asc)
        .map_err(error)?;
    db.all(q).map_err(error)
}
fn null_ids<D: Database>(db: &D, null: bool) -> Result<Vec<i64>, String>
where
    D::Error: std::fmt::Debug,
{
    let mut q = Scalar::select(PageLimit::new(5).unwrap()).map_err(error)?;
    let note = Scalar::note().map_err(error)?;
    q.filter(if null {
        note.is_null()
    } else {
        note.is_not_null()
    })
    .map_err(error)?;
    q.order_by(&Scalar::id().map_err(error)?, Order::Asc)
        .map_err(error)?;
    Ok(db
        .all(q)
        .map_err(error)?
        .into_iter()
        .map(|r| r.id.get())
        .collect())
}
pub fn verify<D: Database>(db: &D) -> Result<(), String>
where
    D::Error: std::fmt::Debug,
{
    let r = rows(db)?;
    assert_eq!(r.len(), 4);
    assert_eq!(r[0].clock_time, Time::new(0, 0, 0, 1));
    assert_eq!(r[1].clock_time, None);
    assert_eq!(r[2].clock_time, Time::new(0, 0, 0, 0));
    assert_eq!(r[3].clock_time, Time::new(23, 59, 59, 999999));
    assert_eq!(r[0].due, Date::new(2024, 2, 29));
    assert_eq!(r[1].due, None);
    assert_eq!(r[2].due, Date::new(1000, 1, 1));
    assert_eq!(r[3].due, Date::new(9999, 12, 31));
    assert_eq!(r[0].id, Id::new(1).unwrap());
    assert_eq!(r[0].flag, Some(false));
    assert_eq!(r[0].note, None);
    assert_eq!(r[0].label, text(b"fallback-label"));
    assert_eq!(r[0].version, Id::new(2).unwrap());
    assert_eq!(r[1].id, Id::new(2).unwrap());
    assert_eq!(r[1].flag, None);
    assert_eq!(r[1].note, None);
    assert_eq!(r[1].label, text(b"true"));
    assert_eq!(r[1].version, Id::new(1).unwrap());
    assert_eq!(r[2].id, Id::new(3).unwrap());
    assert_eq!(r[2].flag, Some(true));
    assert_eq!(r[2].note, Some(text(b"")));
    assert_eq!(r[2].label, text(b"false"));
    assert_eq!(r[2].version, Id::new(1).unwrap());
    assert_eq!(r[3].id, Id::new(4).unwrap());
    assert_eq!(r[3].flag, Some(false));
    assert_eq!(r[3].note, Some(text("café".as_bytes())));
    assert_eq!(r[3].label, text(b"true"));
    assert_eq!(null_ids(db, true)?, vec![1, 2]);
    assert_eq!(null_ids(db, false)?, vec![3, 4]);
    Ok(())
}
pub fn check<D: Database>(db: &D) -> Result<(), String>
where
    D::Tx: WriteSession,
    D::Error: std::fmt::Debug,
{
    assert_eq!(true.to_bind_bytes(), b"1");
    assert_eq!(false.to_bind_bytes(), b"0");
    assert_eq!(text(b"true").to_bind_bytes(), b"true");
    let first = db
        .insert(
            Scalar::insert()
                .map_err(error)?
                .set(Scalar::id().map_err(error)?, &Id::new(1).unwrap())
                .map_err(error)?,
        )
        .map_err(error)?
        .ok_or("missing default row")?;
    assert_eq!(first.clock_time, Time::new(12, 34, 56, 123456));
    assert!(Scalar::clock_time()
        .map_err(error)?
        .cast(b"24:00:00")
        .is_err());
    assert!(Scalar::insert()
        .map_err(error)?
        .set(
            Scalar::clock_time().map_err(error)?,
            &Time::new(24, 0, 0, 0).unwrap()
        )
        .is_err());
    assert!(Time::parse(b"-01:00:00").is_none());
    assert!(Time::parse(b"23:59:59.1234567").is_none());
    assert_eq!(first.due, Date::new(2000, 2, 29));
    assert!(Date::new(1900, 2, 29).is_none());
    assert!(Date::new(2024, 2, 30).is_none());
    assert_eq!(first.flag, Some(false));
    assert_eq!(first.note, Some(text(b"fallback-note")));
    assert_eq!(first.label, text(b"fallback-label"));
    db.insert(
        Scalar::insert()
            .map_err(error)?
            .set(Scalar::id().map_err(error)?, &Id::new(2).unwrap())
            .map_err(error)?
            .set_null(Scalar::clock_time().map_err(error)?)
            .map_err(error)?
            .set_null(Scalar::due().map_err(error)?)
            .map_err(error)?
            .set_null(Scalar::flag().map_err(error)?)
            .map_err(error)?
            .set_null(Scalar::note().map_err(error)?)
            .map_err(error)?
            .set(Scalar::label().map_err(error)?, &text(b"true"))
            .map_err(error)?,
    )
    .map_err(error)?;
    let third = db
        .insert(
            Scalar::insert()
                .map_err(error)?
                .set(Scalar::id().map_err(error)?, &Id::new(3).unwrap())
                .map_err(error)?
                .set(
                    Scalar::clock_time().map_err(error)?,
                    &Time::new(0, 0, 0, 0).unwrap(),
                )
                .map_err(error)?
                .set(Scalar::flag().map_err(error)?, &true)
                .map_err(error)?
                .set(Scalar::note().map_err(error)?, &text(b""))
                .map_err(error)?
                .set(
                    Scalar::due().map_err(error)?,
                    &Date::new(1000, 1, 1).unwrap(),
                )
                .map_err(error)?
                .set(Scalar::label().map_err(error)?, &text(b"false"))
                .map_err(error)?,
        )
        .map_err(error)?
        .ok_or("missing empty row")?;
    assert_eq!(third.flag, Some(true));
    assert_eq!(third.note, Some(text(b"")));
    assert_eq!(third.label, text(b"false"));
    db.insert(
        Scalar::insert()
            .map_err(error)?
            .set(Scalar::id().map_err(error)?, &Id::new(4).unwrap())
            .map_err(error)?
            .set(
                Scalar::due().map_err(error)?,
                &Date::new(9999, 12, 31).unwrap(),
            )
            .map_err(error)?
            .set(
                Scalar::clock_time().map_err(error)?,
                &Time::new(23, 59, 59, 999999).unwrap(),
            )
            .map_err(error)?
            .set(Scalar::flag().map_err(error)?, &false)
            .map_err(error)?
            .set(Scalar::note().map_err(error)?, &text("café".as_bytes()))
            .map_err(error)?
            .set(Scalar::label().map_err(error)?, &text(b"true"))
            .map_err(error)?,
    )
    .map_err(error)?;
    assert_eq!(null_ids(db, true)?, vec![2]);
    assert_eq!(null_ids(db, false)?, vec![1, 3, 4]);
    // NULL comes before the ordinary binding and pending version slot.
    let row = db
        .update(
            Scalar::update(Scalar::id().map_err(error)?, &Id::new(1).unwrap())
                .map_err(error)?
                .set(
                    Scalar::clock_time().map_err(error)?,
                    &Time::new(0, 0, 0, 1).unwrap(),
                )
                .map_err(error)?
                .expect_version(Id::new(1).unwrap())
                .map_err(error)?
                .set(
                    Scalar::due().map_err(error)?,
                    &Date::new(2024, 2, 29).unwrap(),
                )
                .map_err(error)?
                .set_null(Scalar::note().map_err(error)?)
                .map_err(error)?
                .set(Scalar::flag().map_err(error)?, &false)
                .map_err(error)?,
        )
        .map_err(error)?
        .ok_or("missing mixed update")?;
    assert_eq!(row.version, Id::new(2).unwrap());
    let mut tx = db.begin().map_err(error)?;
    let changed = tx
        .update(
            Scalar::update(Scalar::id().map_err(error)?, &Id::new(1).unwrap())
                .map_err(error)?
                .set(
                    Scalar::clock_time().map_err(error)?,
                    &Time::new(1, 2, 3, 456789).unwrap(),
                )
                .map_err(error)?
                .expect_version(Id::new(2).unwrap())
                .map_err(error)?
                .set(
                    Scalar::due().map_err(error)?,
                    &Date::new(1970, 1, 1).unwrap(),
                )
                .map_err(error)?,
        )
        .map_err(error)?
        .ok_or("missing date rollback row")?;
    assert_eq!(changed.clock_time, Time::new(1, 2, 3, 456789));
    assert_eq!(changed.due, Date::new(1970, 1, 1));
    tx.rollback().map_err(error)?;
    verify(db)
}
