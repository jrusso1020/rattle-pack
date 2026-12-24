//! Run with scripts/showcase constraints on an empty, disposable PostgreSQL.
use pack_db::postgres::{Error, PgTransaction};
use pack_db::schema::{
    BigInt, Change, Check, CheckExpr, Column, Compare, Deferrable, Exclude, Exclusion,
    ExclusionMethod, ForeignKey, Kind, RangeType, Table, Text as SqlText, Unique,
};
use pack_db::{
    model, BuildError, ConstraintKind, Database, Date, FieldCode, FieldError, Id, Insert,
    LocalTimestamp, Migration, PageLimit, PgRange, Postgres, PostgresSchema, SandboxError,
    SavepointError, SavepointSession, Text, Time, Timestamp, TransactionError, WriteError,
    WriteResult, WriteSession,
};

model! {
    pub struct Booking("bookings") {
        pub reference: Text(24),
        pub room: Id => "room_id",
        pub slot: i64,
    }
}

model! {
    pub struct Room("rooms") { pub id: Id }
}

fn bookings() -> Migration {
    let rooms = Table::new("rooms")
        .add("id", BigInt::new())
        .primary_key(&["id"]);
    let bookings = Table::new("bookings")
        .add("reference", SqlText::new())
        .add("room_id", BigInt::new())
        .add("slot", BigInt::new());
    Migration::schema(
        1,
        "bookings",
        PostgresSchema,
        &[
            Change::CreateTable(rooms),
            Change::CreateTable(bookings),
            Change::AddUnique(Unique::new("booking_reference", "bookings", &["reference"])),
            Change::AddForeignKey(ForeignKey::new(
                "booking_room",
                "bookings",
                "rooms",
                &[("room_id", "id")],
            )),
            Change::AddCheck(Check::new(
                "positive_slot",
                "bookings",
                CheckExpr::Integer("slot", Compare::Gt, 0),
            )),
            Change::AddExclusion(Exclusion::new(
                "occupied_slot",
                "bookings",
                ExclusionMethod::BTree,
                &[Exclude::Equal("room_id"), Exclude::Equal("slot")],
            )),
        ],
    )
    .unwrap()
}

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
    Migration::schema(
        2,
        "room_hours",
        PostgresSchema,
        &[
            Change::CreateTable(hours),
            Change::AddCheck(Check::new(
                "valid_hours",
                "room_hours",
                CheckExpr::Columns("opens_at", Compare::Lt, "closes_at"),
            )),
        ],
    )
    .unwrap()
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

model! {
    pub struct Reservation("reservations") {
        #[generated]
        pub id: Id,
        pub during: PgRange<Timestamp>,
    }
}

fn occupied_time() -> Exclusion {
    Exclusion::new(
        "occupied_time",
        "reservations",
        ExclusionMethod::Gist,
        &[Exclude::Overlaps("during")],
    )
}

fn reservations() -> Migration {
    // One shared studio. The database enforces exclusivity even if two
    // callers try to book the same time after both see an available slot.
    let studio = Table::new("reservations")
        .add("id", Kind::Identity)
        .add("during", Kind::Range(RangeType::Timestamp));
    Migration::schema(
        3,
        "reservations",
        PostgresSchema,
        &[
            Change::CreateTable(studio),
            Change::AddExclusion(occupied_time()),
            Change::AddCheck(Check::new(
                "nonempty_time",
                "reservations",
                CheckExpr::NonEmptyRange("during"),
            )),
        ],
    )
    .unwrap()
}

fn studio(db: &Postgres<'_>) -> Result<(Reservation, Reservation), BuildError> {
    let start = Timestamp::parse(b"2024-02-29T12:00:00Z").unwrap();
    let handoff = Timestamp::parse(b"2024-02-29T13:00:00Z").unwrap();
    let end = Timestamp::parse(b"2024-02-29T14:00:00Z").unwrap();
    let extended = Timestamp::parse(b"2024-02-29T14:30:00Z").unwrap();
    let first = PgRange::half_open(start, handoff).unwrap();
    let second = PgRange::half_open(handoff, end).unwrap();
    let during = Reservation::during()?;
    let reserve = |period: &PgRange<Timestamp>| Reservation::insert()?.set(during, period);
    let morning = db.insert(reserve(&first)?).unwrap().unwrap();
    let afternoon = db.insert(reserve(&second)?).unwrap().unwrap();
    assert_eq!(morning.during, first);
    assert_eq!(afternoon.during, second);

    // A failed attempt to extend the morning must leave both bookings intact.
    let conflict = Reservation::update(Reservation::id()?, &morning.id)?
        .set(during, &PgRange::half_open(start, end).unwrap())?
        .constraint(ConstraintKind::Exclusion, during, "occupied_time")?;
    expect_field(db.update(conflict), "during", ConstraintKind::Exclusion);
    let invalid =
        reserve(&PgRange::empty())?.constraint(ConstraintKind::Check, during, "nonempty_time")?;
    expect_field(db.insert(invalid), "during", ConstraintKind::Check);

    let longer = PgRange::half_open(handoff, extended).unwrap();
    let edit = afternoon.edit(Reservation::id()?)?.set(during, &longer)?;
    let updated = db.update(edit.into_update().unwrap()).unwrap().unwrap();
    assert_eq!(updated.during, longer);
    let mut at_handoff = Reservation::select(PageLimit::new(2).unwrap())?;
    at_handoff.filter(during.contains_value(&handoff))?;
    assert_eq!(
        db.pluck(at_handoff, Reservation::id()?).unwrap(),
        vec![afternoon.id]
    );

    let mut matching = Reservation::select(PageLimit::new(1).unwrap())?;
    matching.filter(during.adjacent(&first))?;
    matching.filter(during.overlaps(&second))?;
    matching.filter(during.contains(&second))?;
    matching.filter(during.contained_by(&PgRange::unbounded()))?;
    assert_eq!(db.pluck_one(matching, during).unwrap(), Some(longer));
    println!("Adjacent reservations share a handoff. The database rejected an overlap and an empty booking.");
    Ok((morning, updated))
}

fn swaps() -> Migration {
    // Keep booking_reference immediate for ON CONFLICT. Only the slot
    // and time constraints need to allow temporary collisions.
    Migration::schema(
        4,
        "swaps",
        PostgresSchema,
        &[
            Change::DropConstraint("bookings", "occupied_slot"),
            Change::AddUnique(
                Unique::new("unique_slot", "bookings", &["room_id", "slot"])
                    .deferrable(Deferrable::InitiallyDeferred),
            ),
            Change::DropConstraint("reservations", "occupied_time"),
            Change::AddExclusion(occupied_time().deferrable(Deferrable::InitiallyDeferred)),
        ],
    )
    .unwrap()
}

#[derive(Debug)]
pub enum SwapFailure {
    Write(Box<WriteError<Error>>),
    Stale(Id),
}

fn swap_times(db: &Postgres<'_>, (a, b): (Reservation, Reservation)) -> Result<(), BuildError> {
    use pack_db::postgres::Constraint;
    let move_to = |row: &Reservation, target: &Reservation| {
        Reservation::update(Reservation::id()?, &row.id)?
            .filter(Reservation::during()?, &row.during)?
            .set(Reservation::during()?, &target.during)
    };

    // A successful UPDATE can still violate a deferred constraint. Tests
    // must catch the same conflict even though the sandbox never commits.
    let overlap = move_to(&a, &b)?;
    let trial = db.sandbox(|tx| {
        let saved = tx.update(overlap)?.expect("pending reservation");
        assert_eq!(saved.during, b.during);
        Ok::<_, WriteError<Error>>(())
    });
    assert!(matches!(trial,
        Err(SandboxError::Check { error: Error::Constraint(v), rollback: None })
        if v.kind == Constraint::Exclusion && v.matches("public", "reservations", "occupied_time")));

    // A single move conflicts at commit, after the UPDATE returns a row.
    assert!(matches!(db.update(move_to(&a, &b)?),
        Err(TransactionError::Commit(Error::Constraint(v)))
        if v.kind == Constraint::Exclusion && v.matches("public", "reservations", "occupied_time")));
    let setup = Text::parse(b"setup", 24).unwrap();
    let duplicate = Booking::update(Booking::reference()?, &setup)?.set(Booking::slot()?, &1)?;
    assert!(matches!(db.update(duplicate),
        Err(TransactionError::Commit(Error::Constraint(v)))
        if v.kind == Constraint::Unique && v.matches("public", "bookings", "unique_slot")));

    // Match the original intervals as well as the IDs. A missing or
    // rescheduled second reservation must undo the first move.
    let swap = |second: &Reservation| {
        db.transaction(|tx| {
            for (row, target) in [(&a, second), (second, &a)] {
                let write = |e| SwapFailure::Write(Box::new(e));
                let change = move_to(row, target)
                    .map_err(WriteError::Build)
                    .map_err(write)?;
                tx.update(change)
                    .map_err(write)?
                    .ok_or(SwapFailure::Stale(row.id))?;
            }
            Ok(())
        })
    };
    let stale = Reservation {
        id: b.id,
        during: PgRange::half_open(
            Timestamp::parse(b"2024-02-29T15:00:00Z").unwrap(),
            Timestamp::parse(b"2024-02-29T16:00:00Z").unwrap(),
        )
        .unwrap(),
    };
    assert!(
        matches!(swap(&stale), Err(TransactionError::Operation(SwapFailure::Stale(id))) if id == b.id)
    );
    swap(&b).unwrap();
    println!("A lone move failed at commit. Swapping both studio reservations succeeded.");
    Ok(())
}

fn main() {
    let db = Postgres::new(5432, "pack", "postgres").unwrap();
    let changes = [bookings(), schedule(), reservations(), swaps()];
    db.migrate_to(&changes, 3).unwrap();
    let room = Room::insert()
        .unwrap()
        .set(Room::id().unwrap(), &Id::new(1).unwrap())
        .unwrap();
    db.insert(room).unwrap().unwrap();
    room_hours(&db).unwrap();
    let pair_of_times = studio(&db).unwrap();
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
    db.migrate(&changes).unwrap();
    swap_times(&db, pair_of_times).unwrap();
    println!(
        "Unique, reference, check and exclusion errors mapped. Unmatched failures stayed private."
    );
}
