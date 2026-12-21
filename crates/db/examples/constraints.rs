//! Run with scripts/showcase constraints on an empty, disposable PostgreSQL.
use pack_db::postgres::{Error, PgTransaction};
use pack_db::schema::{BigInt, Change, Column, Kind, Table};
use pack_db::{
    model, BuildError, ConstraintKind, Database, Date, FieldCode, FieldError, Id, Insert,
    LocalTimestamp, Migration, PageLimit, Postgres, PostgresSchema, SavepointError,
    SavepointSession, Text, Time, TransactionError, WriteError, WriteResult, WriteSession,
};

model! {
    pub struct Booking("bookings") {
        pub reference: Text(24),
        pub room: Id => "room_id",
        pub slot: i64,
    }
}

const SCHEMA: &str = "
CREATE TABLE public.rooms (id bigint PRIMARY KEY);
INSERT INTO public.rooms VALUES (1);
CREATE TABLE public.bookings (
    reference text NOT NULL CONSTRAINT booking_reference UNIQUE,
    room_id bigint NOT NULL CONSTRAINT booking_room REFERENCES public.rooms(id),
    slot bigint NOT NULL CONSTRAINT positive_slot CHECK (slot > 0),
    CONSTRAINT occupied_slot EXCLUDE USING btree (room_id WITH =, slot WITH =)
);";

fn booking(reference: &str, room: i64, slot: i64) -> Result<Insert<Booking>, BuildError> {
    let reference = Text::parse(reference.as_bytes(), 24).unwrap();
    Booking::insert()?
        .set(Booking::reference()?, &reference)?
        .set(Booking::room()?, &Id::new(room).unwrap())?
        .set(Booking::slot()?, &slot)?
        .constraint(
            ConstraintKind::Unique,
            Booking::reference()?,
            "booking_reference",
        )?
        .constraint(ConstraintKind::ForeignKey, Booking::room()?, "booking_room")?
        .constraint(ConstraintKind::Check, Booking::slot()?, "positive_slot")?
        .constraint(ConstraintKind::Exclusion, Booking::slot()?, "occupied_slot")
}

fn expect_field<M>(result: WriteResult<M, Error>, field: &'static str, kind: ConstraintKind) {
    let Err(TransactionError::Operation(WriteError::Field(error))) = result else {
        panic!("expected a field error and a successful rollback");
    };
    assert_eq!(
        error,
        FieldError {
            field,
            code: FieldCode::Constraint(kind)
        }
    );
}

type BookingFailure = SavepointError<WriteError<Error>, Error>;

// Keep setup, but take the backup slot if either preferred slot is occupied.
// Only a confirmed rollback of the expected constraint permits a fallback.
fn reserve(tx: &mut PgTransaction) -> Result<Option<Booking>, BookingFailure> {
    tx.savepoint(|group| group.insert(booking("setup", 1, 2)?))?;
    let preferred = tx.savepoint(|group| {
        group.insert(booking("preferred", 1, 3)?)?;
        group.insert(booking("preferred-extra", 1, 1)?)
    });
    match preferred {
        Err(SavepointError::Operation(WriteError::Field(FieldError {
            field: "slot",
            code: FieldCode::Constraint(ConstraintKind::Exclusion),
        }))) => tx.savepoint(|group| group.insert(booking("backup", 1, 4)?)),
        other => other,
    }
}

fn exercise_scopes(db: &Postgres<'_>) {
    // Even after a successful recovery and release, the owner can roll it all back.
    let cancelled = db.transaction(|tx| {
        assert_eq!(reserve(tx).unwrap().unwrap().slot, 4);
        Err::<(), _>("cancelled")
    });
    assert_eq!(cancelled, Err(TransactionError::Operation("cancelled")));

    let confirmed = db.transaction(reserve).unwrap().unwrap();
    assert_eq!(confirmed.reference.as_bytes(), b"backup");
    println!("Kept setup and booked the backup after the preferred pair was rejected.");

    let nested = db.transaction(|tx| {
        let scope = tx.savepoint(|parent| {
            parent.insert(booking("parent", 1, 5).unwrap()).unwrap();
            parent
                .savepoint(|child| child.insert(booking("child", 1, 6)?))
                .unwrap();
            Err::<(), _>("declined")
        });
        assert_eq!(scope, Err(SavepointError::Operation("declined")));
        // Reusing slot 6 shows a released child was undone by its parent.
        tx.insert(booking("confirmed", 1, 6)?)
    });
    assert_eq!(nested.unwrap().unwrap().slot, 6);

    // Swallowing a statement error cannot turn a failed group into a commit.
    let ignored = db.transaction(|tx| {
        tx.insert(booking("discarded", 1, 7)?)?;
        let result = tx.savepoint(|group| {
            assert!(group.insert(booking("original", 1, 8).unwrap()).is_err());
            Ok::<_, ()>(())
        });
        assert_eq!(
            result,
            Err(SavepointError::Release {
                operation: None,
                release: Box::new(Error::TransactionAborted),
            })
        );
        Ok::<_, WriteError<Error>>(())
    });
    assert_eq!(
        ignored,
        Err(TransactionError::Commit(Error::TransactionAborted))
    );
    println!(
        "Parent cancellation undid a released child. Ignoring a rejected write prevented commit."
    );
}

model! {
    pub struct RoomHours("room_hours") {
        #[insert_only]
        pub room: Id => "room_id",
        #[insert_only]
        pub day: Date => "service_day",
        pub opens: Time => "opens_at",
        pub closes: Time => "closes_at",
        pub cutoff: Option<LocalTimestamp> => "booking_cutoff",
    }
}

fn schedule() -> Migration {
    let hours = Table::new("room_hours")
        .add("room_id", BigInt::new().references("rooms", "id"))
        .add("service_day", Kind::Date)
        .add("opens_at", Kind::Time)
        .add("closes_at", Kind::Time)
        .column(Column::new("booking_cutoff", Kind::LocalTimestamp).nullable())
        .primary_key(&["room_id", "service_day"]);
    Migration::schema(2, "room_hours", PostgresSchema, &[
        Change::CreateTable(hours),
        Change::Sql("ALTER TABLE public.room_hours ADD CONSTRAINT valid_hours CHECK (opens_at < closes_at);"),
    ]).unwrap()
}

fn room_hours(db: &Postgres<'_>) -> Result<(), BuildError> {
    let room = Id::new(1).unwrap();
    let day = Date::new(2024, 2, 29).unwrap();
    let opens = Time::parse(b"09:30:00.125").unwrap();
    let closes = Time::new(24, 0, 0, 0).unwrap();
    let hours = RoomHours::insert()?
        .set(RoomHours::room()?, &room)?
        .set(RoomHours::day()?, &day)?
        .set(RoomHours::opens()?, &opens)?
        .set(RoomHours::closes()?, &closes)?
        .set_null(RoomHours::cutoff()?)?;
    let saved = db.insert(hours).unwrap().unwrap();
    assert_eq!(
        (saved.day, saved.opens, saved.closes, saved.cutoff),
        (day, opens, closes, None)
    );

    let cutoff = LocalTimestamp::parse(b"2024-02-28T18:00:00.000001").unwrap();
    let change = || RoomHours::update(RoomHours::room()?, &room)?.filter(RoomHours::day()?, &day);
    let edit = change()?.set(RoomHours::cutoff()?, &cutoff)?;
    assert_eq!(db.update(edit).unwrap().unwrap().cutoff, Some(cutoff));
    let invalid = change()?.set(RoomHours::closes()?, &opens)?.constraint(
        ConstraintKind::Check,
        RoomHours::closes()?,
        "valid_hours",
    )?;
    expect_field(db.update(invalid), "closes", ConstraintKind::Check);

    let mut query = RoomHours::select(PageLimit::new(1).unwrap())?;
    query.eq(&RoomHours::room()?, &room)?;
    query.eq(&RoomHours::day()?, &day)?;
    let columns = (RoomHours::closes()?, RoomHours::cutoff()?.optional());
    assert_eq!(
        db.pluck_one(query, columns).unwrap(),
        Some((closes, Some(cutoff)))
    );
    println!("Leap day hours and local cutoff survived a rejected closing time.");
    Ok(())
}

fn main() {
    let db = Postgres::new(5432, "pack", "postgres").unwrap();
    db.migrate(&[Migration::new(1, "bookings", SCHEMA), schedule()])
        .unwrap();
    room_hours(&db).unwrap();
    let saved = db
        .insert(booking("original", 1, 1).unwrap())
        .unwrap()
        .unwrap();

    expect_field(
        db.insert(booking("original", 1, 2).unwrap()),
        "reference",
        ConstraintKind::Unique,
    );
    expect_field(
        db.insert(booking("missing", 2, 2).unwrap()),
        "room",
        ConstraintKind::ForeignKey,
    );
    expect_field(
        db.insert(booking("occupied", 1, 1).unwrap()),
        "slot",
        ConstraintKind::Exclusion,
    );

    // Scope the edit by its unique reference, independent of the room or slot.
    let invalid_slot = || {
        saved
            .edit(Booking::reference().unwrap())
            .unwrap()
            .set(Booking::slot().unwrap(), &0)
            .unwrap()
            .into_update()
            .unwrap()
    };
    let change = invalid_slot()
        .constraint(
            ConstraintKind::Check,
            Booking::slot().unwrap(),
            "positive_slot",
        )
        .unwrap();
    expect_field(db.update(change), "slot", ConstraintKind::Check);

    // Neither an incorrect name nor an incorrect category can label a field.
    for (kind, name) in [
        (ConstraintKind::Check, "other_check"),
        (ConstraintKind::Unique, "positive_slot"),
    ] {
        let unmapped = invalid_slot()
            .constraint(kind, Booking::slot().unwrap(), name)
            .unwrap();
        assert!(matches!(
            db.update(unmapped),
            Err(TransactionError::Operation(WriteError::Adapter(
                Error::Constraint(_)
            )))
        ));
    }

    // An explicit conflict skip still returns no row.
    let skip = booking("original", 1, 2)
        .unwrap()
        .on_conflict_do_nothing(Booking::reference().unwrap())
        .unwrap();
    assert!(db.insert(skip).unwrap().is_none());

    let pair = db.transaction(|tx| {
        tx.insert(booking("first", 1, 2)?)?;
        tx.insert(booking("second", 1, 2)?)
    });
    expect_field(pair, "slot", ConstraintKind::Exclusion);
    exercise_scopes(&db);
    println!(
        "Unique, reference, check and exclusion errors mapped. Unmatched failures stayed private."
    );
}
