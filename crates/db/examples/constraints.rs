//! Run with scripts/showcase constraints on an empty, disposable PostgreSQL.
use pack_db::postgres::Error;
use pack_db::{
    model, BuildError, ConstraintKind, Database, FieldCode, FieldError, Id, Insert, Migration,
    Postgres, Text, TransactionError, WriteError, WriteResult, WriteSession,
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

fn expect_field(result: WriteResult<Booking, Error>, field: &'static str, kind: ConstraintKind) {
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

fn main() {
    let db = Postgres::new(5432, "pack", "postgres").unwrap();
    db.migrate(&[Migration::new(1, "bookings", SCHEMA)])
        .unwrap();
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
    println!(
        "Unique, reference, check and exclusion errors mapped. Unmatched failures stayed private."
    );
}
