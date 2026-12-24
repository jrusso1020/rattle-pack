//! Run scripts/showcase fields against a fresh disposable PostgreSQL database.
use pack_db::schema::{
    AlterColumn::SetDefault, ArrayType, Change, Column, DefaultValue, Index, IndexMethod, Kind,
    Table,
};
use pack_db::{
    db_enum, embed, model, validate, BindValue, BuildError, CastValue, CustomField, Database,
    EmbedSegment, Embedded, EmbeddedRecord, FetchError, FieldCode, Id, Jsonb, Migration, Order,
    PageLimit, PgArray, Postgres, PostgresSchema, RowError, Session, TransactionError, WriteError,
    WriteSession,
};

// Desk staff enter #7. Storage, comparisons and typed queries use room number 7.
#[derive(Debug, PartialEq, Eq)]
pub struct Room(Id);

impl CastValue for Room {
    fn cast_bytes(input: &[u8]) -> Result<Self, FieldCode> {
        let number = input.strip_prefix(b"#").ok_or(FieldCode::InvalidValue)?;
        Self::decode_bytes(number)
    }

    fn decode_bytes(stored: &[u8]) -> Result<Self, FieldCode> {
        Id::cast_bytes(stored).map(Self)
    }
}

impl BindValue for Room {
    fn to_bind_bytes(&self) -> Vec<u8> {
        self.0.to_bind_bytes()
    }
}

impl CustomField for Room {}

db_enum! {
    pub enum Stage { Waiting => "waiting", OnHold => "owner's hold" }
}
db_enum! {
    pub enum Service: i64 { Economy => -2, Standard => 0, Express => 90 }
}

model! {
    pub struct Parcel("parcels") {
        #[generated]
        pub id: Id,
        pub room: Room => "room_number",
        pub stage: Stage,
        pub service: Option<Service> => "service_code",
    }
}

const SCHEMA: &str = "
CREATE TYPE public.parcel_stage AS ENUM ('waiting', 'owner''s hold', 'rerouted');
CREATE TABLE public.parcels (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    room_number bigint NOT NULL UNIQUE CHECK (room_number > 0),
    stage public.parcel_stage NOT NULL DEFAULT 'rerouted',
    service_code bigint CHECK (service_code IN (-2, 0, 90))
);
INSERT INTO public.parcels (room_number) VALUES (9);";

fn receive(db: &Postgres<'_>) -> Result<(), BuildError> {
    let room = Parcel::room()?.cast(b"#7").unwrap();
    let insert = Parcel::insert()?
        .set(Parcel::room()?, &room)?
        .set(Parcel::stage()?, &Stage::Waiting)?;
    let saved = db.insert(insert).unwrap().unwrap();
    assert_eq!(saved.room, room);
    assert_eq!(saved.service, None);

    let hold = saved
        .edit(Parcel::id()?)?
        .set(Parcel::stage()?, &Stage::OnHold)?
        .set(Parcel::service()?, &Service::Economy)?;
    let updated = db.update(hold.into_update().unwrap()).unwrap().unwrap();
    assert_eq!(updated.stage, Stage::OnHold);
    let same = updated.edit(Parcel::id()?)?.set(Parcel::room()?, &room)?;
    assert!(same.into_update().is_none());

    let mut query = Parcel::select(PageLimit::new(1).unwrap())?;
    query.eq(&Parcel::room()?, &room)?;
    query.eq(&Parcel::stage()?, &Stage::OnHold)?;
    query.eq(&Parcel::service()?, &Service::Economy)?;
    let fields = (
        Parcel::room()?,
        Parcel::stage()?,
        Parcel::service()?.optional(),
    );
    assert_eq!(
        db.pluck_one(query, fields).unwrap(),
        Some((room, Stage::OnHold, Some(Service::Economy)))
    );
    println!("Room #7 matched a native PostgreSQL enum and a signed service code.");
    Ok(())
}

// The database knows a newer status. Old clients cannot safely interpret it.
fn unknown_stage(db: &Postgres<'_>) -> Result<(), BuildError> {
    let room = Parcel::room()?;
    let mut query = Parcel::select(PageLimit::new(1).unwrap())?;
    query.eq(&room, &room.cast(b"#9").unwrap())?;
    let invalid = RowError::Invalid {
        column: 2,
        code: FieldCode::NotIncluded,
    };
    assert!(
        matches!(db.optional(query), Err(FetchError::Decode { row: 0, error }) if error == invalid)
    );

    // Omit stage to take the newer server default. The returning row fails
    // decoding, so no new parcel may remain in room 8.
    let insert = Parcel::insert()?.set(room, &room.cast(b"#8").unwrap())?;
    assert!(matches!(db.insert(insert),
        Err(TransactionError::Operation(WriteError::Decode(error))) if error == invalid));
    println!("An unknown label rejected a read and rolled back a defaulted insert.");
    Ok(())
}

model! {
    pub struct Route("routes") {
        #[generated]
        pub id: Id,
        pub labels: PgArray<String>,
        pub stages: PgArray<Stage>,
        pub rooms: Option<PgArray<Room>> => "room_grid",
        pub details: Option<Jsonb>,
    }
}

fn routes() -> Migration {
    let table = Table::new("routes")
        .add("id", Kind::Identity)
        .add("labels", Kind::Array(ArrayType::Text))
        .add("stages", Kind::Array(ArrayType::Text))
        .column(Column::new("room_grid", Kind::Array(ArrayType::BigInt)).nullable());
    Migration::schema(2, "routes", PostgresSchema, &[Change::CreateTable(table)]).unwrap()
}

fn plan_route(db: &Postgres<'_>) -> Result<(), BuildError> {
    let empty = PgArray::new(vec![]).unwrap();
    let stages = PgArray::from_values(vec![Stage::Waiting, Stage::OnHold]).unwrap();
    let insert = Route::insert()?
        .set(Route::labels()?, &empty)?
        .set(Route::stages()?, &stages)?;
    let route = db.insert(insert).unwrap().unwrap();
    assert_eq!(route.labels, empty);
    assert_eq!(route.rooms, None);

    let labels = PgArray::new(vec![
        None,
        Some("NULL".to_owned()),
        Some(String::new()),
        Some("café, 2".to_owned()),
        Some("A\"B\\C".to_owned()),
    ])
    .unwrap();
    let rooms = PgArray::with_bounds(
        &[(0, 1), (-1, 0)],
        vec![
            Some(Room::cast_bytes(b"#7").unwrap()),
            None,
            Some(Room::cast_bytes(b"#8").unwrap()),
            Some(Room::cast_bytes(b"#9").unwrap()),
        ],
    )
    .unwrap();
    let edit = route
        .edit(Route::id()?)?
        .set(Route::labels()?, &labels)?
        .set(Route::rooms()?, &rooms)?;
    let saved = db.update(edit.into_update().unwrap()).unwrap().unwrap();
    assert_eq!(saved.labels, labels);
    assert_eq!(saved.rooms.as_ref(), Some(&rooms));
    assert_eq!(rooms.get(&[0, 0]), Some(&None));

    let mut q = Route::select(PageLimit::new(1).unwrap())?;
    let literal = PgArray::from_values(vec!["NULL".to_owned()]).unwrap();
    let held = PgArray::from_values(vec![Stage::OnHold]).unwrap();
    q.filter(Route::labels()?.contains(&literal))?;
    q.filter(Route::stages()?.overlaps(&held))?;
    q.filter(Route::stages()?.contained_by(&stages))?;
    let fields = (Route::stages()?, Route::rooms()?.optional());
    assert_eq!(
        db.pluck_one(q, fields).unwrap(),
        Some((stages, Some(rooms)))
    );
    println!("The route preserved a two-dimensional grid, literal NULL, empty text and SQL NULL.");
    dispatch_route(db, &saved)
}

fn route_details() -> Migration {
    let details = Column::new("details", Kind::Jsonb).nullable();
    Migration::schema(
        3,
        "route_details",
        PostgresSchema,
        &[Change::AddColumn("routes", details)],
    )
    .unwrap()
}

// A second projection over the same table gives the JSONB column a strict shape.
embed! {
    pub struct Stop {
        pub id: Id,
        #[validate(validate::range(1..=99))]
        pub room: i64,
        pub signed: Option<bool>,
    }
}
embed! {
    pub struct Manifest {
        pub stops: Vec<Stop>,
        pub driver: String => "driver's $1",
        pub tracking: Id,
    }
}
model! {
    pub struct Delivery("routes") {
        #[generated]
        pub id: Id,
        pub labels: PgArray<String>,
        pub stages: PgArray<Stage>,
        pub plan: Option<Embedded<Manifest>> => "details",
    }
    virtuals { pub selected: bool = false, }
}

fn check_delivery(db: &Postgres<'_>, route: &Route) -> Result<(), BuildError> {
    let plan = Delivery::plan()?;
    let mut query = Delivery::select(PageLimit::new(1).unwrap())?;
    query.eq(&Delivery::id()?, &route.id)?;
    query.filter(
        plan.path_eq(&["stops", "0", "room"], &Jsonb::integer(7))
            .unwrap(),
    )?;
    let mut delivery = db.optional(query).unwrap().unwrap();
    let original = delivery.plan.take().unwrap();
    assert_eq!(original.document(), route.details.as_ref().unwrap());
    let mut manifest = original.into_inner();
    assert_eq!(manifest.tracking.get(), 9007199254740993);
    assert_eq!(manifest.stops[0].signed, None);

    // Correct the invalid second stop before attempting any write.
    manifest.stops.push(Stop {
        id: Id::new(2).unwrap(),
        room: 100,
        signed: None,
    });
    let error = manifest.validate_embed().unwrap_err();
    assert_eq!(
        error.path,
        [
            EmbedSegment::Field("stops"),
            EmbedSegment::Index(1),
            EmbedSegment::Field("room")
        ]
    );
    manifest.stops[1].room = 8;
    let draft = Embedded::new(manifest).unwrap();
    let mut tx = db.begin().unwrap();
    let insert = Delivery::insert()?
        .set(Delivery::labels()?, &delivery.labels)?
        .set(Delivery::stages()?, &delivery.stages)?
        .set(plan, &draft)?;
    let mut saved = tx.insert(insert).unwrap().unwrap();
    assert_eq!(saved.plan.as_ref(), Some(&draft));
    // Query the stored JSON directly before clearing it and rolling back.
    let mut raw = Route::select(PageLimit::new(1).unwrap())?;
    raw.eq(&Route::id()?, &saved.id)?;
    let stored = tx
        .pluck_one(raw, Route::details()?.optional())
        .unwrap()
        .unwrap()
        .unwrap();
    let stops = stored.get("stops").unwrap().as_array().unwrap();
    assert_eq!(stops.len(), 2);
    assert_eq!(stops[1].get("room"), Some(&Jsonb::integer(8)));
    assert_eq!(stops[1].get("signed"), Some(&Jsonb::null()));
    saved.selected = true;
    let clear = saved.edit(Delivery::id()?)?.set_null(plan)?;
    let cleared = tx.update(clear.into_update().unwrap()).unwrap().unwrap();
    assert!(cleared.plan.is_none());
    assert!(!cleared.selected);
    tx.rollback().unwrap();
    println!(
        "Validated both stops, saved a typed route and cleared its plan. Selection stayed local."
    );
    Ok(())
}

// Two dispatchers read the same route. The second cannot remove a stop
// based on a plan that no longer matches the row.
fn edit_stops(db: &Postgres<'_>, id: Id) -> Result<(), BuildError> {
    use pack_db::EmbedChange::{Insert, Remove, Replace};

    let plan = Delivery::plan()?;
    let by_id = || {
        let mut query = Delivery::select(PageLimit::new(1).unwrap())?;
        query.eq(&Delivery::id()?, &id)?;
        Ok::<_, BuildError>(query)
    };
    let mut other = db.begin().unwrap();
    let stale = other
        .pluck_one(by_id()?, plan.optional())
        .unwrap()
        .unwrap()
        .unwrap();
    let first = db
        .pluck_one(by_id()?, plan.optional())
        .unwrap()
        .unwrap()
        .unwrap();
    let stop = |n, room| Stop {
        id: Id::new(n).unwrap(),
        room,
        signed: None,
    };
    let add = first
        .edit_list(
            Manifest::stops(),
            Stop::id(),
            [Insert(stop(2, 9)), Insert(stop(3, 10))],
        )
        .unwrap();
    let update = || Delivery::update(Delivery::id()?, &id);
    let saved = db
        .update(update()?.set_embed(plan, &add)?)
        .unwrap()
        .unwrap();
    let remove = stale
        .edit_list(Manifest::stops(), Stop::id(), [Remove(Id::new(1).unwrap())])
        .unwrap();
    assert!(other
        .update(update()?.set_embed(plan, &remove)?)
        .unwrap()
        .is_none());
    other.rollback().unwrap();

    // Keep the first stop untouched. Replace the second in place, remove the
    // third and append a new stop, regardless of submission order.
    let current = saved.plan.unwrap();
    let change = current
        .edit_list(
            Manifest::stops(),
            Stop::id(),
            [
                Insert(stop(4, 12)),
                Remove(Id::new(3).unwrap()),
                Replace(stop(2, 11)),
            ],
        )
        .unwrap();
    let saved = db
        .update(update()?.set_embed(plan, &change)?)
        .unwrap()
        .unwrap();
    assert_eq!(saved.plan.as_ref(), Some(change.replacement()));
    println!("The stale removal matched no row. Stops 1, 2 and 4 survived in order.");
    Ok(())
}

fn dispatch_route(db: &Postgres<'_>, route: &Route) -> Result<(), BuildError> {
    let details = Route::details()?;
    let page = PageLimit::new(1).unwrap();
    let mut missing = Route::select(page)?;
    missing.filter(details.is_null())?;
    assert_eq!(
        db.pluck_one(missing, details.optional()).unwrap(),
        Some(None)
    );

    let key = "driver's $1";
    let stop = Jsonb::object([
        ("id", Jsonb::integer(1)),
        ("room", Jsonb::integer(7)),
        ("signed", Jsonb::null()),
    ])
    .unwrap();
    let plan = Jsonb::object([
        ("stops", Jsonb::array(vec![stop]).unwrap()),
        (key, Jsonb::string("Café 🚲").unwrap()),
        ("tracking", Jsonb::integer(9007199254740993)),
    ])
    .unwrap();
    let edit = route.edit(Route::id()?)?.set(details, &plan)?;
    let saved = db.update(edit.into_update().unwrap()).unwrap().unwrap();
    assert_eq!(saved.details.as_ref(), Some(&plan));
    check_delivery(db, &saved)?;

    let mut query = Route::select(page)?;
    query.filter(details.contains(&Jsonb::parse(br#"{"stops":[{"room":7}]}"#).unwrap()))?;
    query.filter(details.contained_by(&plan))?;
    query.filter(details.has_key(key).unwrap())?;
    query.filter(details.has_any_key(&["missing", key]).unwrap())?;
    query.filter(details.has_all_keys(&["stops", key]).unwrap())?;
    query.filter(
        details
            .path_eq(&["stops", "0", "signed"], &Jsonb::null())
            .unwrap(),
    )?;
    assert_eq!(
        db.pluck_one(query, details.optional()).unwrap(),
        Some(Some(plan))
    );

    let mut absent = Route::select(page)?;
    absent.filter(
        details
            .path_eq(&["stops", "0", "missing"], &Jsonb::null())
            .unwrap(),
    )?;
    assert!(db.optional(absent).unwrap().is_none());

    // A draft with an explicit JSON null is visible inside this transaction only.
    let mut tx = db.begin().unwrap();
    let draft = Route::insert()?
        .set(Route::labels()?, &route.labels)?
        .set(Route::stages()?, &route.stages)?
        .set(details, &Jsonb::null())?;
    assert_eq!(
        tx.insert(draft).unwrap().unwrap().details,
        Some(Jsonb::null())
    );
    let mut drafts = Route::select(page)?;
    drafts.eq(&details, &Jsonb::null())?;
    assert_eq!(
        tx.pluck_one(drafts, details.optional()).unwrap(),
        Some(Some(Jsonb::null()))
    );
    tx.rollback().unwrap();
    println!("Route details preserved a large tracking number and distinguished JSON null, SQL NULL and a missing key.");
    edit_stops(db, route.id)
}

fn search_indexes() -> Migration {
    let routes = Index::new("routes_search", "routes")
        .using(IndexMethod::Gin)
        .key("labels")
        .key("details");
    let queue = Index::new("parcels_by_stage", "parcels")
        .key("stage")
        .order_by("service_code", Order::DescNullsLast)
        .include(&["room_number"]);
    Migration::schema(
        4,
        "search_indexes",
        PostgresSchema,
        &[Change::CreateIndex(routes), Change::CreateIndex(queue)],
    )
    .unwrap()
}

// The existing route keeps its labels and stages. ADD COLUMN supplies
// preferences to that route before SET DEFAULT changes future inserts.
fn route_defaults() -> Migration {
    let reminders = Column::new("reminder_minutes", Kind::Array(ArrayType::BigInt))
        .default_value(DefaultValue::BigIntArray(&[60, 15]));
    let preferences = Column::new("preferences", Kind::Jsonb)
        .nullable()
        .default_value(DefaultValue::Jsonb("{}"));
    Migration::schema(
        5,
        "route_defaults",
        PostgresSchema,
        &[
            Change::AddColumn("routes", reminders),
            Change::AddColumn("routes", preferences),
            Change::AlterColumn(
                "routes",
                "preferences",
                SetDefault(DefaultValue::Jsonb(r#"{"copy":"driver's"}"#)),
            ),
            Change::AlterColumn(
                "routes",
                "labels",
                SetDefault(DefaultValue::EmptyArray(ArrayType::Text)),
            ),
            Change::AlterColumn(
                "routes",
                "stages",
                SetDefault(DefaultValue::TextArray(&["owner's hold"])),
            ),
        ],
    )
    .unwrap()
}

model! {
    pub struct RouteSetup("routes") {
        #[generated]
        pub id: Id,
        pub labels: PgArray<String>,
        pub stages: PgArray<Stage>,
        pub reminder_minutes: PgArray<i64>,
        pub preferences: Option<Jsonb>,
    }
}

fn start_routes(db: &Postgres<'_>) -> Result<(), BuildError> {
    let setup = db
        .insert(RouteSetup::insert()?.default_values()?)
        .unwrap()
        .unwrap();
    assert_eq!(setup.labels, PgArray::new(vec![]).unwrap());
    assert_eq!(
        setup.stages,
        PgArray::from_values(vec![Stage::OnHold]).unwrap()
    );
    assert_eq!(
        setup.reminder_minutes,
        PgArray::from_values(vec![60, 15]).unwrap()
    );
    assert_eq!(
        setup.preferences,
        Some(Jsonb::parse(br#"{"copy":"driver's"}"#).unwrap())
    );

    let opt_out = RouteSetup::insert()?.set_null(RouteSetup::preferences()?)?;
    assert_eq!(db.insert(opt_out).unwrap().unwrap().preferences, None);
    println!(
        "Started two routes with default reminders. Only the second opted out of preferences."
    );
    Ok(())
}

fn concurrent_indexes(db: &Postgres<'static>, changes: &[Migration]) {
    use pack_db::migration::MigrationSession;
    use pack_db::postgres::{Constraint, Error};
    use pack_db::ConcurrentIndexError::Driver;
    use std::time::{Duration, Instant};

    let admin = db.with_pool(1, Duration::ZERO).unwrap();
    let budget = Duration::from_secs(15);
    let name = "routes_by_stage";
    let index = Index::new(name, "routes").key("stages");
    let inspect = || {
        let schema = db.inspect_schema("public").unwrap();
        schema
            .table("routes")
            .unwrap()
            .indexes
            .iter()
            .find(|i| i.name == name)
            .map(|i| (i.valid, i.unique))
    };

    // A migration owns the lock. Timing out here must leave no index.
    let mut migration = db.begin().unwrap();
    assert_eq!(migration.migration_version(changes).unwrap(), 5);
    assert_eq!(
        admin.create_index_concurrently("public", &index, Duration::from_millis(100)),
        Err(Driver(Error::QueryCanceled))
    );
    migration.rollback().unwrap();
    assert_eq!(inspect(), None);

    // The new routes share stages. Inspect the failed unique build before
    // explicitly removing the index we just created on this disposable table.
    assert!(matches!(
        admin.create_index_concurrently("public", &index.clone().unique(), budget),
        Err(Driver(Error::Constraint(v))) if v.kind == Constraint::Unique
    ));
    assert_eq!(inspect(), Some((false, true)));
    admin
        .drop_index_concurrently("public", name, budget)
        .unwrap();
    assert_eq!(inspect(), None);

    // Poll outside the writer transaction for a fresh statistics snapshot.
    // Once the build waits on this writer, update other rows independently.
    let mut holder = db.begin().unwrap();
    let first =
        "UPDATE public.routes SET details = details WHERE room_grid IS NOT NULL RETURNING id";
    assert_eq!(holder.query(first, &[], 1).unwrap().len(), 1);
    let index = index.include(&["id"]);
    let worker = admin.clone();
    let plan = index.clone();
    let build =
        std::thread::spawn(move || worker.create_index_concurrently("public", &plan, budget));
    let start = Instant::now();
    let locked = "SELECT 1 FROM pg_catalog.pg_stat_progress_create_index
                  WHERE relid = 'public.routes'::regclass AND command = 'CREATE INDEX CONCURRENTLY'
                  AND phase = 'waiting for writers before build'";
    while db.select(locked, &[], 1).unwrap().is_empty() {
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "index build never waited for the first writer"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut writer = db.begin().unwrap();
    writer.set_lock_timeout(Duration::from_secs(1)).unwrap();
    let next = "UPDATE public.routes SET details = details WHERE room_grid IS NULL RETURNING id";
    assert_eq!(writer.query(next, &[], 2).unwrap().len(), 2);
    writer.rollback().unwrap();
    holder.rollback().unwrap();
    build.join().unwrap().unwrap();
    assert_eq!(admin.pool_stats().unwrap().idle, 1);
    assert_eq!(db.migration_status(changes).unwrap().current(), 5);
    assert_eq!(
        admin.create_index_concurrently("public", &index, budget),
        Err(Driver(Error::Rejected))
    );
    assert_eq!(inspect(), Some((true, false)));
    println!("Rebuilt a failed unique index as a covering index while routes remained writable.");
}

fn main() {
    let db = Postgres::new(5432, "pack", "postgres").unwrap();
    let changes = [
        Migration::new(1, "parcels", SCHEMA),
        routes(),
        route_details(),
        search_indexes(),
        route_defaults(),
    ];
    db.migrate_to(&changes, 4).unwrap();
    receive(&db).unwrap();
    unknown_stage(&db).unwrap();
    plan_route(&db).unwrap();
    assert_eq!(db.migrate(&changes).unwrap().applied().len(), 1);
    assert!(db.migrate(&changes).unwrap().applied().is_empty());
    start_routes(&db).unwrap();
    concurrent_indexes(&db, &changes);
}
