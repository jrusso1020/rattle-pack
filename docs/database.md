# A data layer for Rattle services

## User experience

Use the small vocabulary of [Active Record](https://guides.rubyonrails.org/active_record_basics.html) for creating and finding records. Keep storage explicit with [Ecto's changeset approach](https://hexdocs.pm/ecto/Ecto.Changeset.html). A model is a value. A changeset validates external fields and builds a typed write. Only a repository owns the connection. A handler can test validation without a server or database.

The first vertical slice is a notes application. A new note accepts only a body. The database assigns its identity. A repository inserts the validated value and returns the stored note or finds an optional note by positive ID. Missing records, validation failures and storage failures are distinct outcomes. Unknown inputs can never assign an ID. An application should pass an explicit repository to handlers and use typed operations in its domain.

## Storage contract

1. Model a persisted note with a positive signed 64-bit identity, a body of 1–256 printable ASCII bytes, a positive version and a database-assigned creation time. Reject all-space input. Preserve spelling including punctuation and spaces. A validated body type keeps invalid values out of repository writes. Keep generated IDs and relationships out of writable form fields.
2. Use an explicit table and versioned SQL migration. Repeat critical constraints in the database. Use a separate application role with just the required table and sequence privileges. Use generated or trusted static SQL with bound parameters. Check field counts, types and lengths when decoding a row.
3. Use [PostgreSQL v3 extended queries](https://www.postgresql.org/docs/current/protocol-flow.html#PROTOCOL-FLOW-EXT-QUERY) over one local connection per operation. Require an idle ReadyForQuery and exactly the expected completion before returning data. A failed or ambiguous write must never retry automatically. The default opens a fresh connection. An opt-in [connection pool](#connection-pooling) resets the backend between uses.
4. Start with an isolated development network, no personal data, no secrets and no published ports. Use local trust only inside that network. Notes and Dispatch use disposable loopback databases. To exercise client certificates, use the [mutual TLS example](#postgresql-through-a-mutual-tls-proxy). Production would need separate review of authentication, authorization, resource budgets, migration tooling and audit controls.

## Typed models

Import `model`, `Id`, `Text` and `Model` from [pack_db](../crates/db). The [declaration](../crates/db/model/src/declaration.rs) generates a record, its `Model::from_row` implementation, a projection and typed query columns. It uses explicit field types and source names like [Ecto.Schema](https://hexdocs.pm/ecto/Ecto.Schema.html). Like [Active Record attributes](https://api.rubyonrails.org/classes/ActiveRecord/Attributes/ClassMethods.html), a field's type also governs how it can be queried. All of this works offline.

- Declare `Book("books")` to use the public schema or `Book("catalog", "books")` for a specific schema. Column names default to field names. [Dispatch](../examples/dispatch/src/store.rs) uses `pub project: Id => "project_id"` to keep its record field independent of the database name.
- Use `Id` for positive identities, `i64` for signed integers, `bool` for booleans and `Text(128)` for nonblank printable ASCII up to 128 bytes. `Text(5, valid_status)` also calls an application predicate taking `&Text`. Rejection reports the zero-based column and `InvalidValue`.
- Use [PostgreSQL ranges](#postgresql-ranges) for intervals such as prices, time slots or membership dates.
- Use [embedded records](#embedded-records-and-virtual-fields) for a typed JSONB object or ordered list. Use virtual fields for temporary per-record state.
- Use [JSONB documents](#jsonb-documents) for structured objects, lists and scalars with nested queries.
- Use [PostgreSQL arrays](#postgresql-arrays) for a collection of values of one type, including nullable elements and rectangular grids.
- Use [mapped enums](#mapped-enums) for a closed set of labels or integer codes. Import a [custom field](#custom-fields) when your domain type has its own validation or storage format.
- Use [`Binary(128)`](#binary-fields) for up to 128 raw bytes, including zeros and empty values.
- Use [calendar dates and local times](#calendar-dates-and-local-times) for opening hours, a service date or a deadline in local time. Use a [UTC timestamp](#utc-timestamps) for a specific instant.
- Wrap the type in `Option` for nullable columns. For example, `Option<Text>(128)` accepts SQL NULL and still validates every present subtitle. Equality and range filters take the underlying value. Use `query.is_null(&Book::subtitle()?)?` for missing values or `query.is_not_null(&Book::subtitle()?)?` for present ones. These predicates consume no parameter slots.
- `Book::select(limit)?` creates a query with a checked projection. `query.eq(&Book::author()?, &author_id)?` binds an Id to the mapped column. Each accessor returns a column typed for that specific model. Use `Book::table()?` when composing a lower-level query. The generated names `table`, `select`, `insert`, `update`, `delete`, `edit` and `COLUMNS` are reserved on the record. Use source aliases for columns with those names.
- `Book::COLUMNS` lists source names in decoder order. Match that order in hand-written SELECT and RETURNING lists. Records check exact row width and values, but same-type swaps in raw SQL can go undetected. Implement `Model` directly for custom decoding.

The [offline example](../crates/db/examples/models.rs) exercises these APIs. [Notes](../examples/notes/src/model.rs) reads the ID, body, version, creation time and public UUID. Its separate `NewNote` input permits only a body. Model declarations do not generate DDL or modify recorded migrations.

### Named and composite keys

[Notes](../examples/notes/src/model.rs) looks up a note by ID or public UUID. [Dispatch](../examples/dispatch/src/store.rs) requires a project for either lookup. Its `Ticket::public_key()?.select((project, uuid))?` binds the two values together. Use a named key when leaving out a column would change which records the operation can reach.

In the [shelf example](../crates/db/examples/migrations.rs), two libraries both have a shelf numbered 1. A volume belongs to the shelf identified by its library and shelf number.

```rust
pub mod library {
    use pack_db::{associations, model, BuildError, Id, Insert, Text, Update};

    model! {
        pub struct Shelf("shelves") {
            pub library: Id => "library_id",
            pub number: Id,
        }
        keys { pub identity(library, number); }
    }
    model! {
        pub struct Volume("volumes") {
            pub library: Id => "library_id",
            pub shelf: Id => "shelf_no",
            pub number: Id,
            pub title: Text(64),
        }
        keys {
            pub identity(library, number);
            pub on_shelf(library, shelf, number);
        }
    }
    associations! {
        pub has_many Shelf::volumes(library, number) => Volume::location(library, shelf);
    }

    pub fn shelve(shelf: &Shelf, number: Id, title: &Text) -> Result<Insert<Volume>, BuildError> {
        Shelf::volumes()?.insert_with_key(shelf, &Volume::on_shelf()?, number)?
            .set(Volume::title()?, title)
    }

    pub fn rename(shelf: &Shelf, number: Id, title: &Text) -> Result<Update<Volume>, BuildError> {
        Volume::on_shelf()?.update((shelf.library, shelf.number, number))?
            .set(Volume::title()?, title)
    }
}
```

Like [Ecto composite keys](https://ecto.hexdocs.pm/Ecto.Schema.html#module-primary-keys), a named key groups required fields. As with [Active Record composite lookups](https://guides.rubyonrails.org/active_record_composite_primary_keys.html), order matters. Here `identity` identifies a volume within a library. `on_shelf` also checks its current location. If someone moves the volume, a rename through its previous shelf matches no rows.

- Declare one to eight required fields per key. Fields default to `Id`. Write `keys { pub by_uuid(public_id: Uuid); pub in_project(project, public_id: Uuid); }` for alternate UUID lookups. Use a different name for each method and field.
- Build an insert with `Shelf::identity()?.insert((library, number))?`. Values are bound once, and all key columns are protected against reassignment. For generated IDs, leave them to the database with the ordinary model insert.
- For upserts, use `key.insert(point)?.on_conflict(key.conflict()?)?` to skip duplicates or add `.replace(...)` to the conflict policy. The database needs a matching unique index. Use the actual primary or unique key here. Adding a scope field such as the shelf to a lookup does not create a new index.
- Pass `Shelf::identity()?.select((library, number))?` to `db.optional`. A second result signals a uniqueness error. Use `predicate` to compose a filter, `update` to change other fields, or `delete` to remove the matching record. Updating through a key protects all its columns.
- Pass `Shelf::volumes()?.select(&shelf, limit)?` to `db.all` and `Volume::location()?.select(&volume)?` to `db.optional`. The association pairs columns in declaration order. Its writes bind both owner columns. A child key used by `update_by_key` or `delete_by_key` must be unique within the shelf.
- A required `has_many` link accepts one to eight `Id` or `Uuid` fields. For `insert_with_key`, list those foreign key fields first, in association order, then the local child ID. A mismatched prefix returns `BuildError::ProtectedColumn`. The combined key can contain up to eight fields. For an eight-field owner use `insert(&parent)` and set the local ID separately.
- Enforce uniqueness in PostgreSQL and reference both parent columns with one foreign key. The migration uses `Table::primary_key` and [`Change::AddForeignKey`](#adding-a-foreign-key-to-existing-rows) for that reference. Determine the allowed library in your application before building the key. Independent queries on the model have no implicit scope.
- Run `scripts/showcase migrations` to exercise a wrong-shelf delete, a missing parent and two libraries that share volume numbers.

### Looking up one parent

Use `optional` when a second match would be an error. Like [Ecto.Repo.one](https://hexdocs.pm/ecto/Ecto.Repo.html#c:one/2), it returns an empty result for a missing record. [Active Record's sole](https://api.rubyonrails.org/classes/ActiveRecord/FinderMethods.html#method-i-sole) also rejects duplicates but raises on a missing record.

```rust
pub fn one_shelf<D: pack_db::Database>(db: &D, library_id: pack_db::Id, number: pack_db::Id)
    -> Result<Option<pack_db::WithChildren<library::Shelf, library::Volume>>, pack_db::FetchError<D::Error>>
{
    use library::{Shelf, Volume};
    use pack_db::{Order, PageLimit};

    let shelf = Shelf::identity()?.select((library_id, number))?;
    let mut volumes = Volume::select(PageLimit::new(4).unwrap())?;
    volumes.order_by(&Volume::number()?, Order::Asc)?;
    db.optional(shelf.preload(Shelf::volumes()?, volumes))
}
```

A missing shelf returns `Ok(None)`. An empty shelf returns `Ok(Some(...))` with an empty `children` list. The lookup requests up to two parents even on a one-row page. Two matches give `FetchError::TooManyRows`. Only a single match triggers the child queries, which keep their own limits. Use `session.optional` in a repeatable-read transaction when every statement must see the same snapshot.

For joins, each result row counts. [Notes](../examples/notes/src/model.rs) compares two revisions with projected left joins and [Dispatch](../examples/dispatch/src/store.rs) loads an event with its ticket and project. Use a preload when one parent may have many matching children.

Existing `db.optional::<Shelf>(query)` calls still work. Drivers that override `Database::optional` must accept `impl OptionalQuery<Output = M>` or use the default implementation.

### Reading composite associations

To show the two highest-numbered volumes on each shelf, filter the shelf query to an authorized library. The second query partitions by both library and shelf number. Empty shelves stay in the result.

```rust
pub fn shelf_contents<D: pack_db::Database>(db: &D, library_id: pack_db::Id)
    -> Result<Vec<pack_db::WithChildren<library::Shelf, library::Volume>>, pack_db::FetchError<D::Error>>
{
    use library::{Shelf, Volume};
    use pack_db::{Order, PageLimit};

    let mut shelves = Shelf::select(PageLimit::new(10).unwrap())?;
    shelves.eq(&Shelf::library()?, &library_id)?;
    shelves.order_by(&Shelf::number()?, Order::Asc)?;
    let volumes = Volume::select(PageLimit::new(2).unwrap())?;
    db.all(shelves.preload_per_parent(
        Shelf::volumes()?, volumes, Volume::number()?, Order::Desc,
    )?)
}
```

Choose the operation based on the result you need.

| Goal | Operation |
| --- | --- |
| Read matching pairs in one statement | `shelves.inner_join(Shelf::volumes()?)?` |
| Include shelves without volumes | `shelves.left_join(Shelf::volumes()?)?` |
| Find only empty shelves | `shelves.filter(Shelf::volumes()?.missing()?)?` |
| Share a child page across loaded shelves | `db.children_many(&Shelf::volumes()?, &rows, volumes)` |
| Load each referenced shelf once | `db.parents(&Volume::location()?, &copies, shelves)` |

A join compares both columns and checks both when decoding projected rows. A preload issues one query per populated level. Use `preload` for a shared page or `preload_per_parent` for a [separate limit](#per-parent-limits) on each group. Multiple queries can see different committed data. Use a suitable transaction isolation level when the entire tree needs a consistent snapshot.

PostgreSQL batches bind one array per key field and [expand them together](https://www.postgresql.org/docs/16/functions-array.html). Requesting shelves (2, 1) and (1, 2) excludes (1, 1). Up to 64 input records fit in one batch. Child groups follow the requested order, including empty groups. A standalone inverse query must have room for every distinct key. Nested inverse queries derive their own limit and share the loaded parent within that level. Missing required parents and unexpected rows are errors.

### Linking three or more columns

In the [set list example](../crates/db/examples/nested.rs), each organization numbers its own set lists. Each list starts at take 1, and each take starts at cue 1. Declare the complete link on both sides so a cue update always checks the organization, list and take.

```rust
pub mod recording {
    use pack_db::{associations, model, BuildError, Id, Text, Update};

    model! {
        pub struct Take("takes") { pub org: Id, pub list: Id, pub number: Id, pub name: Text(32) }
    }
    model! {
        pub struct Cue("cues") {
            pub org: Id, pub list: Id, pub take: Id => "take_no",
            pub number: Id, pub label: Text(32),
        }
    }
    associations! {
        pub has_many Take::cues(org, list, number) => Cue::performance(org, list, take);
    }

    pub fn rename(take: &Take, number: Id, label: &Text) -> Result<Update<Cue>, BuildError> {
        Take::cues()?.update_by_key((take.org, take.list, take.number), Cue::number()?, &number)?
            .set(Cue::label()?, label)
    }
}
```

Use a [composite foreign key](https://hexdocs.pm/ecto/multi-tenancy-with-foreign-keys.html) in the database too. As in [Active Record](https://guides.rubyonrails.org/active_record_composite_primary_keys.html), specify the child fields in the same order as their parent fields. Use the complete tuple for a joined page checkpoint. A batch with eight key fields leaves seven of the 15 filter bindings for your own conditions. For optional links and changesets, see [unlinking part of a composite key](#unlinking-part-of-a-composite-key).

Run `scripts/showcase nested` to see a cue edit, a rejected cross-organization reference and a page resumed for just one take.

### Resuming one shelf

Use [`join_per_parent`](#paging-children-per-parent) to load the shelves and their volumes in one statement. Pass the full shelf identity to `after`. For example, if shelf 8 in library 4 returned volumes 7 and 6, pass `Some((shelf_number, last_volume))` with 8 and 6. Only that shelf resumes below 6. Every other shelf starts at its highest volume number.

```rust
pub fn shelf_pages<D: pack_db::Database>(
    db: &D,
    library_id: pack_db::Id,
    resume: Option<(pack_db::Id, pack_db::Id)>,
) -> Result<Vec<pack_db::WithChildren<library::Shelf, library::Volume>>, pack_db::FetchError<D::Error>>
{
    use library::{Shelf, Volume};
    use pack_db::{Order, PageLimit};

    let mut shelves = Shelf::select(PageLimit::new(10).unwrap())?;
    shelves.eq(&Shelf::library()?, &library_id)?;
    let mut pages = shelves.join_per_parent(
        Shelf::volumes()?, Volume::select(PageLimit::new(2).unwrap())?,
        Volume::number()?, Order::Desc,
    )?;
    if let Some((shelf_number, last_volume)) = resume {
        pages.after((library_id, shelf_number), last_volume)?;
    }
    db.all(pages)
}
```

Let the compiler infer the owner type from the association. If you previously wrote `join_per_parent::<Book, Option<Id>, _>` for a nullable link, use `join_per_parent::<Book, _, _>` or omit the type arguments. A checkpoint always identifies an existing parent.

Keep the authorized library filter on the parent query. A checkpoint only controls where the child page starts. The [runnable example](../crates/db/examples/migrations.rs) uses a second child field to break a tie on priority. Run `scripts/showcase migrations` to compare the result with SQL window ranks.

For optional pairs and edits, see [nested writes with composite owners](#nested-writes-with-composite-owners).

### PostgreSQL ranges

A pass valid through leap day includes February 29. The next pass starts March 1. PostgreSQL stores an inclusive end date as the following exclusive date. `PgRange<Date>` does the same as soon as you construct it, so reading the pass back does not trigger a change.

```rust
pub mod passes {
    use std::ops::Bound::Included;
    use pack_db::schema::{Kind, RangeType, Table};
    use pack_db::{model, BuildError, Date, FieldCode, Id, PageLimit, PgRange, Select};

    model! {
        pub struct Pass("passes") {
            #[generated]
            pub id: Id,
            pub valid: PgRange<Date> => "valid_dates",
        }
    }

    pub fn table() -> Table {
        Table::new("passes")
            .add("id", Kind::Identity)
            .add("valid_dates", Kind::Range(RangeType::Date))
    }

    pub fn through(start: Date, last_day: Date) -> Result<PgRange<Date>, FieldCode> {
        PgRange::new(Included(start), Included(last_day))
    }

    pub fn active(day: Date, limit: PageLimit) -> Result<Select<Pass>, BuildError> {
        let mut query = Pass::select(limit)?;
        query.filter(Pass::valid()?.contains_value(&day))?;
        Ok(query)
    }
}
```

| Model field | Schema element | PostgreSQL |
| --- | --- | --- |
| `PgRange<i32>` | `RangeType::Integer` | `int4range` |
| `PgRange<i64>` | `RangeType::BigInt` | `int8range` |
| `PgRange<Decimal>` | `RangeType::Decimal` | `numrange` |
| `PgRange<Date>` | `RangeType::Date` | `daterange` |
| `PgRange<LocalTimestamp>` | `RangeType::LocalTimestamp` | `tsrange` |
| `PgRange<Timestamp>` | `RangeType::Timestamp` | `tstzrange` |

- Use `PgRange::half_open(start, end)` for an inclusive start and exclusive end. For other combinations, use `PgRange::new(lower, upper)` with `std::ops::Bound::{Included, Excluded, Unbounded}`. Use `PgRange::unbounded()` for all points and `PgRange::empty()` for no points. A missing range requires `Option<PgRange<T>>`.
- `bounds()` returns the normalized pair, or `None` for an empty range. Test a point in memory with `range.contains(&point)`. On a column, use `contains_value(&point)` for a point and `contains(&range)`, `contained_by(&range)`, `overlaps(&range)` or `adjacent(&range)` for two ranges. The database determines adjacency. Containment includes an empty subrange.
- `PgRange::parse` accepts `empty` or two comma-separated bounds with bracket or parenthesis delimiters. Omit a bound for an open end. Use each scalar's grammar, including optional quotes around timestamps. Reversed bounds, explicit infinity values and unrepresentable successors are errors. Integer and date ranges normalize to an inclusive lower and exclusive upper when bounded. Decimal and timestamp ranges retain their endpoint choices. The input and binding each fit 8,192 bytes.
- Use a [database exclusion constraint](#named-checks-unique-keys-and-exclusions) when conflicting bookings must be impossible. A prior availability check alone can race. Run `scripts/showcase constraints` for [studio reservations](../crates/db/examples/constraints.rs) with a GiST exclusion constraint, mapped errors, adjacent bookings and [independent checks](../scripts/test-constraints) from another time zone.

### JSONB documents

A carrier can attach different delivery instructions to each shipment. Keep the shipment ID in a regular column and put the variable instructions in `Jsonb`. Use `Option<Jsonb>` for a column that can also be SQL NULL.

```rust
pub mod shipments {
    use pack_db::schema::{Column, Kind, Table};
    use pack_db::{model, BuildError, FieldCode, Id, Insert, Jsonb, PageLimit, Select};

    model! {
        pub struct Shipment("shipments") {
            #[generated]
            pub id: Id,
            pub instructions: Option<Jsonb>,
        }
    }

    pub fn table() -> Table {
        Table::new("shipments")
            .add("id", Kind::Identity)
            .column(Column::new("instructions", Kind::Jsonb).nullable())
    }

    pub fn instructions(desk: &str) -> Result<Jsonb, FieldCode> {
        Jsonb::object([
            ("desk", Jsonb::string(desk)?),
            ("signed", Jsonb::null()),
            ("fragile", Jsonb::boolean(true)),
        ])
    }

    pub fn receive(value: &Jsonb) -> Result<Insert<Shipment>, BuildError> {
        Shipment::insert()?.set(Shipment::instructions()?, value)
    }

    pub fn unsigned(limit: PageLimit) -> Result<Select<Shipment>, BuildError> {
        let mut query = Shipment::select(limit)?;
        let instructions = Shipment::instructions()?;
        let unsigned = instructions.path_eq(&["signed"], &Jsonb::null())
            .expect("fixed path fits a text array");
        query.filter(unsigned)?;
        Ok(query)
    }
}
```

Call `db.insert(shipments::receive(&value)?)` to store instructions and `db.all(shipments::unsigned(limit)?)` to find shipments explicitly awaiting a signature. A missing signature field means the carrier supplied no signature information. It falls outside this query.

| Stored value | Rust observation | Query on a column called `c` |
| --- | --- | --- |
| SQL NULL | `None` | `c.is_null()` |
| JSON `null` | `Some(Jsonb::null())` | `c.eq(&Jsonb::null())` |
| `{}` | `value.get("signed") == None` | `c.eq(&Jsonb::parse(b"{}")?)` |
| `{"signed":null}` | `value.get("signed") == Some(&Jsonb::null())` | `c.path_eq(&["signed"], &Jsonb::null())?` |

- Construct values with `null`, `boolean`, `integer`, `number` (exact `Decimal`), `string`, `array` and `object`. Read them with `is_null`, `as_bool`, `as_number`, `as_str`, `as_array`, `as_object` and `get`. Parse one UTF-8 document with `Jsonb::parse(bytes)`. To enforce domain rules at input and on stored rows, add `#[validate(rule)]` to the model and cast with `Shipment::instructions()?.cast(bytes)`.
- For tracked edits, numeric scale and object key order do not affect equality. The last duplicate name wins. Array order matters. Numeric input can use exponents. Encoding removes insignificant zeros. The library rejects NUL, malformed escapes, invalid surrogate pairs and nesting beyond 32 containers. Input, encoded text and the total expanded numeric data each have an 8,192-byte budget. Independent database writers must respect these read limits.
- PostgreSQL [JSONB operators](https://www.postgresql.org/docs/16/functions-json.html) include `contains` and `contained_by` for documents, plus `has_key`, `has_any_key` and `has_all_keys` for top-level keys or string array elements. Key methods return a checked predicate. `path_eq(&["stops", "0", "room"], &Jsonb::integer(7))` compares a nested value in the first stop. Both the path and the value use separate bindings. A missing path never equals JSON null.
- Declare `PgArray<Jsonb>` with `Kind::Array(ArrayType::Jsonb)` for PostgreSQL `jsonb[]`. To store one JSON array in a `jsonb` column, use `Jsonb::array`. Run `scripts/showcase fields` for [typed route details](../crates/db/examples/fields.rs) and [independent SQL checks](../scripts/test-fields).

### Embedded records and virtual fields

A delivery has one plan. The plan contains an ordered list of stops. Use `embed!` to declare each object and `Embedded<Plan>` for a validated value that can be stored in a `Kind::Jsonb` column. To store a list directly, use `Embedded<Vec<Stop>>`.

```rust
pub mod route_plans {
    use pack_db::{embed, model, validate, BuildError, Embedded, Id, Insert};

    embed! {
        pub struct Stop {
            pub id: Id,
            #[validate(validate::range(1..=99))]
            pub room: i64,
            pub signed: Option<bool>,
        }
    }
    embed! {
        pub struct Plan {
            pub driver: String => "driver_name",
            pub stops: Vec<Stop>,
        }
    }
    model! {
        pub struct Delivery("deliveries") {
            #[generated]
            pub id: Id,
            pub plan: Option<Embedded<Plan>>,
        }
        virtuals { pub selected: bool = false, }
    }

    pub fn schedule(plan: &Embedded<Plan>) -> Result<Insert<Delivery>, BuildError> {
        Delivery::insert()?.set(Delivery::plan()?, plan)
    }
}
```

For request data, use `Delivery::plan()?.cast_embed(bytes)`. An invalid second room reports the path `plan`, `stops`, index `1`, `room` and the rule's error code. The error retains only declared field names and positions. Use `Embedded::<Plan>::parse(bytes)` for a standalone document. Ordinary `cast` and row decoding keep their existing field and column errors.

For typed data, build `let checked = Embedded::new(plan)?`, then call `db.insert(route_plans::schedule(&checked)?)`. To fix errors in place, import `EmbeddedRecord` and call `plan.validate_embed()` before moving it. A field rule receives a reference to the declared type, including the option for an optional member. Use `String` for UTF-8, `Text` for printable nonblank ASCII, or a typed number, boolean, UUID, date or time. Applications can implement `EmbedValue` for additional member types.

- Read the typed record with `value()` and its stored shape with `document()`. A missing optional member and JSON null both load as `None`. The document retains the difference. An explicit replacement writes `None` as JSON null. A present value that would also encode as JSON null, such as `Some(None)`, is rejected. SQL NULL means the entire optional plan is absent. JSON null in place of a plan is invalid.
- Unknown keys and duplicate declared names fail validation. Duplicate input keys follow PostgreSQL JSONB semantics and keep the last value. The existing 8192-byte and 32-level JSONB limits apply. Use [untyped JSONB](#jsonb-documents) when additional keys must survive schema changes.
- Use `into_inner()` to take ownership, edit the record, then validate a replacement with `Embedded::new`. Tracked edits compare stored JSONB values. A replacement overwrites the whole document. Use [optimistic locking](#typed-writes-and-associations) to detect concurrent changes. The same JSONB containment, key and path filters work on typed columns.
- The `virtuals` block follows any `keys` block. Its fields are ordinary instance data. Each read and each returned row initializes them from their declared defaults. They have no query methods and consume no SQL columns.

Run `scripts/showcase fields` for the [route example](../crates/db/examples/fields.rs). It reads an existing document through both models, validates a second stop and checks the stored JSON before rolling the draft back.

### Editing an embedded list by ID

Suppose two dispatchers load the same delivery. One changes a room while the other adds a stop. Use the loaded plan to prepare a patch, then apply it with `set_embed`. PostgreSQL checks the original document and the delivery ID in one update. The second writer can reload the plan and resolve the difference if the first writer has already saved.

```rust
pub mod route_edits {
    use super::route_plans::{Delivery, Plan, Stop};
    use pack_db::{BuildError, EmbedChange, EmbedListError, EmbedPatch, Embedded, Id, Update};

    pub fn reroute(
        current: &Embedded<Plan>, changed: Stop, cancelled: Id, extra: Stop,
    ) -> Result<EmbedPatch<'_, Plan>, EmbedListError> {
        current.edit_list(Plan::stops(), Stop::id(), [
            EmbedChange::Replace(changed),
            EmbedChange::Remove(cancelled),
            EmbedChange::Insert(extra),
        ])
    }

    pub fn save(id: Id, patch: &EmbedPatch<'_, Plan>)
        -> Result<Option<Update<Delivery>>, BuildError>
    {
        if !patch.changed() {
            return Ok(None);
        }
        let update = Delivery::update(Delivery::id()?, &id)?;
        Ok(Some(update.set_embed(Delivery::plan()?, patch)?))
    }
}
```

Call `route_edits::save(delivery.id, &patch)?` to prepare a statement. `None` here means there is no change. For `Some(update)`, call `db.update(update)`. A successful execution returning `None` means the document or row no longer matches the scope. Keep authorization filters on the update. Add a version guard when you must also detect changes that were later reverted.

- Select a required `Id` or `Uuid` member. Use `current.edit_items(Stop::id(), changes)` for a root `Embedded<Vec<Stop>>`. Use `edit_list` for a list field in an object.
- A replacement supplies the complete item with its existing ID. It keeps its position. Inserts append in submission order. Omitted items and unrelated document fields retain their exact JSONB values. Only `Remove` deletes an item.
- Repeating an ID, inserting an existing ID or replacing or removing an unknown ID fails. Error indexes refer to the submitted operations. `DuplicateStored` identifies the duplicate in the loaded list. Both member and document validation run before saving.
- Preview `patch.replacement()` to inspect the result. Passing the patch to `set_embed` keeps the stale-write check. A plain `set` is an unconditional assignment within the supplied row scope.

The [route example](../crates/db/examples/fields.rs) opens two sessions on the same plan. Run `scripts/showcase fields` to check the stale edit and the final stop order against [independent SQL](../scripts/test-fields).

### PostgreSQL arrays

Declare `PgArray<T>` for a required array and `Option<PgArray<T>>` when the entire column can be NULL. For example, the [parcel route](../crates/db/examples/fields.rs) has text labels, an array of mapped statuses and an optional grid of custom room numbers.

```rust
pub mod routes {
    use pack_db::schema::{ArrayType, Column, Kind, Table};
    use pack_db::{model, BuildError, Id, PageLimit, PgArray, Select};

    model! {
        pub struct Route("routes") {
            #[generated]
            pub id: Id,
            pub labels: PgArray<String>,
            pub rooms: Option<PgArray<i64>> => "room_grid",
        }
    }

    pub fn table() -> Table {
        Table::new("routes")
            .add("id", Kind::Identity)
            .add("labels", Kind::Array(ArrayType::Text))
            .column(Column::new("room_grid", Kind::Array(ArrayType::BigInt)).nullable())
    }

    pub fn matching(labels: &PgArray<String>, limit: PageLimit)
        -> Result<Select<Route>, BuildError>
    {
        let mut q = Route::select(limit)?;
        q.filter(Route::labels()?.contains(labels))?;
        Ok(q)
    }
}
```

| Value | Constructor or assignment |
| --- | --- |
| Missing array | `set_null(Route::rooms()?)` |
| Empty array | `PgArray::<i64>::new(vec![])` |
| Array containing SQL NULL | `PgArray::<i64>::new(vec![None])` |
| Two text labels | `PgArray::from_values(vec![String::from("NULL"), String::from("east, west")])` |
| Two rows with custom indexes | `PgArray::with_bounds(&[(0, 1), (-1, 0)], vec![Some(7), None, Some(8), Some(9)])` |

The three constructors return `Result<_, FieldCode>`. Empty arrays have no dimensions. Other arrays have one to six dimensions. The simple constructors start at index 1. With explicit bounds, supply inclusive lower and upper indexes and the elements in row-major order, last index changing fastest. In the grid above, `get(&[0, -1])` returns `Some(&Some(7))`, `get(&[0, 0])` returns `Some(&None)`, and an out-of-bounds subscript returns `None`. Use `bounds()` and `elements()` for a full scan.

- PostgreSQL [array operators](https://www.postgresql.org/docs/16/functions-array.html) take a single bound parameter. `contains` uses `@>`, `contained_by` uses `<@` and `overlaps` uses `&&`. Containment ignores duplicate counts. Use equality to compare order, dimensions and lower bounds. Use `is_null()` on the column to find a missing array.
- Use `String` for UTF-8 text, including empty strings. `Text` retains its nonblank printable ASCII contract. The scalar database types, mapped enums and custom fields retain their own codecs. Use `from_values` for typed input. `Column::cast` on a serialized array uses the external element grammar. Records, projections and `Row::array` use the stored grammar.
- The library accepts a bounded subset of [PostgreSQL array syntax](https://www.postgresql.org/docs/16/arrays.html#ARRAYS-IO) with commas as separators. Quote strings containing whitespace or punctuation. Unquoted `NULL` denotes a missing element. A quoted `"NULL"` is text. The parser checks rectangular shape, escaping and explicit bounds. Both the input and the resulting encoded parameter must fit 8,192 bytes. A zero byte in text is invalid. Keep PostgreSQL's default `array_nulls` setting.
- Run `scripts/showcase fields` to compare the saved grid and labels through a [second SQL connection](../scripts/test-fields). A PostgreSQL array column does not enforce a specific shape or this driver's size limit. Add a database constraint if independent writers also need a limit.

### Mapped enums

Declare variants once and use them in typed reads and writes. [Dispatch](../examples/dispatch/src/store.rs) declares `Priority` and `TicketStatus` separately. Assigning a priority to a status column fails to compile. The application matches `TicketStatus::InProgress` internally and keeps the public label `doing` for PostgreSQL, JSON and framed history.

```rust
pub mod deliveries {
    use pack_db::{db_enum, model, BuildError, Id, Update};

    db_enum! {
        pub enum Stage {
            Waiting => "waiting",
            OnHold => "owner's hold",
        }
    }

    db_enum! {
        pub enum Service: i64 {
            Economy => -2,
            Standard => 0,
            Express => 90,
        }
    }

    model! {
        pub struct Delivery("deliveries") {
            #[generated]
            pub id: Id,
            pub stage: Stage,
            pub service: Option<Service> => "service_code",
        }
    }

    pub fn hold(id: Id) -> Result<Update<Delivery>, BuildError> {
        Delivery::update(Delivery::id()?, &id)?
            .filter(Delivery::stage()?, &Stage::Waiting)?
            .set(Delivery::stage()?, &Stage::OnHold)?
            .set(Delivery::service()?, &Service::Economy)
    }
}
```

| Operation | Text label | Integer code |
| --- | --- | --- |
| List variants | `Stage::VALUES` | `Service::VALUES` |
| List corresponding stored values | `Stage::LABELS` | `Service::CODES` |
| Read a value | `Stage::from_label("waiting")` | `Service::from_i64(-2)` |
| Get the stored representation | `Stage::OnHold.as_str()` | `Service::Economy.as_i64()` |
| Validate external bytes | `Delivery::stage()?.cast(b"waiting")` | `Delivery::service()?.cast(b"-2")` |

- If Rattle reports a `compile_error!` at `db_enum!`, look for `""` or a repeated label literal. Rust distinguishes these two errors. Repeated integer codes also fail to compile.
- The model checks resolved labels before building a column or table. Blank, invalid, oversized or equivalent values return `BuildError::InvalidFieldType`. This catches different spellings of the same value, such as `"open"` and `r"open"`.
- Assign every mapping explicitly. Reordering variants preserves stored values. Labels are distinct, case-sensitive, nonblank printable ASCII up to 8,192 bytes. Integer codes are distinct signed 64-bit values. Unknown values return `None` from the direct lookup helpers. Column casts report field errors, including the usual length and text checks before membership. Only a missing optional value becomes `None` in a loaded record.
- Use PostgreSQL `text` with a check constraint, an existing [native enum](https://www.postgresql.org/docs/16/datatype-enum.html) or `bigint` for the corresponding representation. Native enum labels have a separate server length limit and database-defined order. A typed query binds the stored label or code. The database determines sort order. No ordering trait is generated for the Rust enum.
- For a new table, preview a checked text column with `schema::Text::new().one_of(Stage::LABELS)`. Freeze the actual label list in a recorded migration. Updating a live enum declaration must never change an installed migration. Before a new value can appear in stored rows or server defaults, update every reader that may see it.
- Run `scripts/showcase fields` for the [parcel desk](../crates/db/examples/fields.rs). It binds a native enum containing an apostrophe, an optional signed code and a custom room number. An older reader rejects an unfamiliar label. A returned default with that label rolls back the write, as [independent SQL](../scripts/test-fields) verifies.

### Custom fields

Give an application value a private representation and implement `CastValue`, `BindValue` and `PartialEq`. Opt into `model!` with `CustomField`. The model can then declare the type by its imported name, including `Option<T>`. The [Notes application](../examples/notes/src/model.rs) stores a `NoteBody` in both a note and each of its revisions. Its HTTP input permits only that field.

For example, a parcel desk accepts room numbers like `#7` but stores a positive integer. The database must return `7`. Accepting a form value from the database could hide a broken query.

```rust
pub mod parcels {
    use pack_db::{model, BindValue, CastValue, CustomField, FieldCode, Id};

    #[derive(Debug, PartialEq, Eq)]
    pub struct Room(Id);

    impl CastValue for Room {
        fn cast_bytes(input: &[u8]) -> Result<Self, FieldCode> {
            let digits = input.strip_prefix(b"#").ok_or(FieldCode::InvalidValue)?;
            Self::decode_bytes(digits)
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

    model! {
        pub struct Parcel("parcels") {
            #[generated]
            pub id: Id,
            pub room: Option<Room> => "room_number",
        }
    }
}
```

- `Parcel::room()?.cast(b"#7")` and `cast!` process external input. Records, projections and `Row::custom::<Room>(index)` use `decode_bytes`, which defaults to `cast_bytes`. SQL NULL bypasses decoding only on optional fields.
- Return a single unquoted text parameter from `to_bind_bytes`. The PostgreSQL adapter accepts up to 8,192 bytes without a zero byte. Keep raw SQL out of this method. Existing columns need a compatible database type and constraints.
- Make every stored value round-trip to an equal Rust value. Tracked edits compare `PartialEq` before writing. Filters use the database's equality, ordering and collation. Choose those rules together, especially before using an ordered type in a composite cursor. The library cannot prove their agreement.
- Model rules run after casting and decoding, and on assignments. Use a checked constructor so even values built for queries satisfy the underlying type's invariants.

### Generated and insert-only fields

Use `#[generated]` when PostgreSQL supplies a value. Use `#[insert_only]` when the application supplies it once. Both fields stay available in filters, conflict targets and the returned record.

```rust
pub mod inventory {
    use pack_db::{model, BuildError, Id, Insert, Text, Timestamp, Uuid};

    model! {
        pub struct Item("stock") {
            #[generated]
            pub id: Id,
            #[insert_only]
            pub sku: Text(24),
            pub depot: Id => "depot_id",
            pub aisle: Option<Text>(8),
            #[generated]
            pub ready_to_ship: bool,
        }
    }
    model! {
        pub struct Run("import_runs") {
            #[generated]
            pub id: Uuid,
            #[generated]
            pub started_at: Timestamp,
        }
    }

    pub fn new_item(sku: &Text, depot: Id) -> Result<Insert<Item>, BuildError> {
        Item::insert()?.set(Item::sku()?, sku)?.set(Item::depot()?, &depot)
    }

    pub fn start_run() -> Result<Insert<Run>, BuildError> {
        Run::insert()?.default_values()
    }
}
```

| Declaration | Insert a value | Update or replace on conflict |
| --- | --- | --- |
| Plain field | Yes | Yes |
| `#[insert_only]` | Yes | No |
| `#[generated]` | No | No |
| `#[updated_at]` | Database default | Maintained automatically |
| [`#[lock_version]`](#declaring-a-lock-version) | Database default | Increment on a matching update. Reject replacement on conflict. |

Run `scripts/showcase bulk` for the [complete inventory example](../crates/db/examples/bulk.rs). The database calculates `ready_to_ship` from the item's state and aisle. The example reads that value from the rows returned by a bulk edit and an upsert. Single writes and returning batches decode the full model projection. Count-only methods return counts. An insert that skips a conflict returns no row.

- `BuildError::ReadOnly { column }` names the physical column. The rule covers `set`, `set_null`, `set_default`, tracked edits including unchanged assignments, link writes and optimistic increments. The check uses `Model::field_write`, so manually constructing a column for the same SQL name preserves the policy. Manual models default to `FieldWrite::Writable`.
- `default_values()` explicitly requests database defaults for every field. It uses one PostgreSQL statement per row in a batch. A plain empty builder returns `EmptyWrite`. Combining defaults and assignments returns `MixedDefaults`. Mixing different row shapes in a batch returns `InconsistentBatch`.
- [Notes](../examples/notes/src/model.rs) leaves ID, creation time and UUID to PostgreSQL. [Dispatch](../examples/dispatch/src/store.rs) sets the project when creating a ticket and protects it during moves. Use input allowlists and database grants too. A model contract applies to that model's typed writes. Other models and direct SQL have their own rules.

### Resetting a field to its default

Omit a column on insert to accept its [database default](#typed-column-defaults). On update, omission leaves the field alone. Use `set_default` to ask PostgreSQL to evaluate the current default for each matching row.

```rust
pub fn reset_aisle(depot: pack_db::Id, item: pack_db::Id)
    -> Result<pack_db::Update<inventory::Item>, pack_db::BuildError>
{
    use inventory::Item;
    Item::update(Item::id()?, &item)?
        .filter(Item::depot()?, &depot)?
        .set_default(Item::aisle()?)
}
```

- [PostgreSQL](https://www.postgresql.org/docs/16/sql-update.html) uses SQL NULL when no default is defined. A required column without a default can therefore reject a reset. Use `set_null` to explicitly clear a nullable column regardless of its default.
- A reset uses no binding slot. The same protected columns and scope checks apply as for `set`. The [inventory example](../crates/db/examples/bulk.rs) restores five items to pending, clears their aisles and rejects a stale retry through the version predicate.
- On a tracked edit, `set_default` counts as a change because the database computes the result. Assign the original value again to cancel it. A direct update rejects assigning the same column twice.

### Automatic timestamps

Use `schema::Table::timestamps()` to add required `created_at` and `updated_at` columns. PostgreSQL supplies both values on insert. Declare the creation time as `#[generated]` and the modification time as `#[updated_at]` so the model maintains it on typed updates.

```rust
pub mod releases {
    use pack_db::{model, BuildError, Id, Text, Timestamp, Update};
    use pack_db::schema::{Kind, Table, Text as SqlText};

    model! {
        pub struct Release("releases") {
            #[generated]
            pub id: Id,
            pub title: Text(48),
            #[generated]
            pub created_at: Timestamp,
            #[updated_at]
            pub updated_at: Timestamp,
        }
    }

    pub fn table() -> Table {
        Table::new("releases")
            .add("id", Kind::Identity)
            .add("title", SqlText::new().printable(48))
            .timestamps()
    }

    pub fn rename(record: &Release, title: &Text) -> Result<Option<Update<Release>>, BuildError> {
        Ok(record.edit(Release::id()?)?.set(Release::title()?, title)?.into_update())
    }
}
```

- Use `Change::CreateTable(releases::table())` in a migration. For existing tables or custom names, add each column with `Kind::StatementTimestamp` and map the matching model field, for example `#[updated_at] pub modified: Timestamp => "changed_at"`. Existing rows receive the statement time when the column is added. A model can have one automatic update column and it must be a required `Timestamp`.
- [PostgreSQL's statement clock](https://www.postgresql.org/docs/16/functions-datetime.html#FUNCTIONS-DATETIME-CURRENT) gives all changed rows in a statement the same instant. Different statements in one transaction or separate chunks of an import can have different times. Keep a version counter for concurrency checks. Existing `Kind::Timestamp { default_now: true }` uses the transaction start time.
- An unchanged tracked edit returns `None` and emits no UPDATE. Assigning equal bound values, including two NULLs, preserves the old time on updates and conflict replacements. An explicit `set_default` advances the clock even when the default happens to equal the old value. The statement can still affect the row and fire triggers. Incrementing an optimistic version advances the clock even when the other assignments match. Skipped conflicts and stale updates leave it untouched.
- Only typed writes that include the update clock in their model projection maintain it. Give the writer SELECT and UPDATE privileges on that column. Other SQL writers must maintain it separately. No trigger is installed. See the [inventory example](../crates/db/examples/bulk.rs) for a replay with changed and unchanged rows.

### UUID keys and relationships

Use `pack_db::Uuid` for model fields and `pack_db::schema::Uuid` for migrations. This example calls the second type `SqlUuid`. The [book catalog](../crates/db/examples/migrations.rs) imports an edition with a known key and lets PostgreSQL generate a key for another edition. Run it with `scripts/showcase migrations`.

```rust
pub mod catalog_keys {
    use pack_db::{associations, model, BuildError, Insert, Uuid};
    use pack_db::schema::{Change, Column, Table, Uuid as SqlUuid};

    model! { pub struct Edition("editions") { pub id: Uuid } }
    model! {
        pub struct BookCopy("book_copies") {
            pub id: Uuid,
            pub edition: Option<Uuid> => "edition_id",
        }
    }
    associations! {
        pub has_many Edition::copies(id: Uuid) => BookCopy::owner(edition?);
    }

    pub fn tables() -> Vec<Change> {
        let editions = Table::new("editions")
            .add("id", SqlUuid::new().generated())
            .primary_key(&["id"]);
        let copies = Table::new("book_copies")
            .add("id", SqlUuid::new().generated())
            .column(Column::new("edition_id", SqlUuid::new().references("editions", "id")).nullable())
            .primary_key(&["id"]);
        vec![Change::CreateTable(editions), Change::CreateTable(copies)]
    }

    pub fn add_copy(edition: Uuid) -> Result<Insert<BookCopy>, BuildError> {
        Edition::copies()?.insert_by_key(edition)
    }
}
```

- `Uuid::parse` accepts exactly 36 bytes in the form `00112233-4455-6677-8899-aabbccddeeff`. Uppercase hex works too. Use `Uuid::from_bytes` with a raw 16-byte array. The text parser rejects braces, misplaced or missing hyphens and non-hex digits. It accepts all versions, including the nil UUID. Display and parameter binding use lowercase. This separates the two inputs supported by [Ecto.UUID](https://hexdocs.pm/ecto/Ecto.UUID.html) and uses [PostgreSQL's standard output](https://www.postgresql.org/docs/16/datatype-uuid.html).
- For assigned keys, use `SqlUuid::new()` and set the value on the insert. For generated keys, add `.generated()` and omit the value. The returned model contains the UUID. [Active Record's PostgreSQL adapter](https://guides.rubyonrails.org/active_record_postgresql.html#uuid-primary-keys) also uses a database default for UUID keys. The default permits explicit values. Enforce write restrictions through the application and database grants.
- The parent annotation `id: Uuid` sets the key type for both directions. A trailing `?` on the child selects `Option<Uuid>`. The default parent key type is `Id`. Like [Ecto's foreign key configuration](https://hexdocs.pm/ecto/Ecto.Schema.html), this choice must match the field definitions. Keep the database foreign key in the migration. Enforce uniqueness on the foreign key for `has_one`.
- UUID owners work with direct `has_many`, `has_one` and `belongs_to` reads, nested preloads, joins and scoped writes. An insert by key returns no row when the owner is missing. A loaded parent uses `Edition::copies()?.insert(&edition)?`. [Many-to-many links](#many-to-many-reads) can mix key types. [Nested changesets](#nested-writes-with-uuid-keys) also support either key type. Version counters still use `Id`.
- To keep numeric relationships and add a public lookup key, follow [Notes](../examples/notes) or [Dispatch](../examples/dispatch). Each adds a unique UUID column to existing data. A UUID conveys no authority to read or change a record. Always apply the caller's access scope. Adding a random default can rewrite existing rows and lock the table. Plan large migrations separately.

### Binary fields

Store a small thumbnail as PostgreSQL `bytea`. Give the column and model the same byte limit. An existing cover starts with SQL NULL. Assigning an empty slice stores a present, zero-length value. Use `set_null` to remove it.

```rust
pub mod covers {
    use pack_db::schema::{Change, Column, Kind};
    use pack_db::{model, Binary, BuildError, Update, Uuid};

    model! {
        pub struct CoverArt("covers") {
            #[insert_only]
            pub edition: Uuid => "edition_id",
            pub thumbnail: Option<Binary>(4095),
        }
    }

    pub fn add_thumbnail() -> Change {
        let column = Column::new("thumbnail", Kind::Binary(4095)).nullable();
        Change::AddColumn("covers", column)
    }

    pub fn save(edition: Uuid, image: &Binary) -> Result<Update<CoverArt>, BuildError> {
        CoverArt::update(CoverArt::edition()?, &edition)?
            .set(CoverArt::thumbnail()?, image)
    }
}
```

- Pass raw bytes to `Binary::new(&[0, 255])` or `CoverArt::thumbnail()?.cast(bytes)`. A column cast also enforces any smaller field limit. Read the original bytes with `as_bytes()`. No UTF-8 conversion is involved.
- Choose a maximum from 1 to `Binary::MAX_BYTES` (4,095). A larger value fails with `FieldCode::TooLong`. The migration adds an `octet_length` check for independent writers. Empty data is valid for any limit.
- Keep PostgreSQL's default [hex output](https://www.postgresql.org/docs/16/datatype-binary.html). The driver uses text parameters. Two prefix bytes and two digits per byte fit its 8,192-byte budget. Only the database decoder interprets the prefix. A raw input that looks like hex survives unchanged. Malformed or legacy escape output fails decoding.

Run `scripts/showcase migrations` for the [version 5 upgrade](../crates/db/examples/migrations.rs) and [independent byte comparison](../scripts/test-migrations).

### Calendar dates and local times

A room opens at 09:30 on a particular service day. Both values should stay the same when the database session changes time zone. Store them separately. Use a local timestamp when a rule combines a date and a wall-clock time, such as the booking cutoff on the previous evening.

| Model type | Migration kind | PostgreSQL column | Example input |
| --- | --- | --- | --- |
| `Date` | `Kind::Date` | `date` | `2024-02-29` |
| `Time` | `Kind::Time` | `time without time zone` | `09:30:00.125` |
| `LocalTimestamp` | `Kind::LocalTimestamp` | `timestamp without time zone` | `2024-02-28T18:00:00.000001` |

```rust
pub mod schedule {
    use pack_db::{model, BuildError, Date, Id, LocalTimestamp, Time, Update};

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

    pub fn set_cutoff(room: Id, day: Date, at: LocalTimestamp)
        -> Result<Update<RoomHours>, BuildError>
    {
        RoomHours::update(RoomHours::room()?, &room)?
            .filter(RoomHours::day()?, &day)?
            .set(RoomHours::cutoff()?, &at)
    }
}
```

Run `scripts/showcase constraints` for the [migration, insert, update and projection](../crates/db/examples/constraints.rs). A check constraint rejects a closing time equal to the opening time. [Independent SQL](../scripts/test-constraints) verifies that the original hours and the edited cutoff survive in another session.

- Parse ASCII bytes with `Date::parse(b"2024-02-29")`, `Time::parse(b"09:30:00")` or `LocalTimestamp::parse(b"2024-02-28 18:00:00")`. Each returns `None` on invalid input. The local timestamp accepts a space or `T` between the date and time. Keep PostgreSQL's ISO `DateStyle`.
- Use years 0001 through 9999 and zero to six fractional digits. Times display with six digits. A standalone `Time` allows [PostgreSQL's end of day](https://www.postgresql.org/docs/16/datatype-datetime.html) at `24:00:00`. For a local timestamp use midnight on the next date.
- All three types reject offsets and `Z`. A local timestamp alone cannot distinguish repeated hours during a daylight saving change. Resolve the zone in your application when you need an instant. Use `Timestamp` for automatic update times.
- Columns support typed filters, ordering, grouping, `min()` and `max()`. Use `Option<LocalTimestamp>` for an optional cutoff, then `RoomHours::cutoff()?.optional()` to read it in a projection.

### UTC timestamps

Use `Timestamp` for PostgreSQL `timestamptz` and `Option<Timestamp>` for a nullable instant. For example, a job can have a known start and no completion time yet.

```rust
pub mod jobs {
    use pack_db::{model, BuildError, Id, Insert, Timestamp};

    model! {
        pub struct Job("jobs") {
            pub id: Id,
            pub started_at: Timestamp,
            pub finished_at: Option<Timestamp>,
        }
    }

    pub fn start(at: Timestamp) -> Result<Insert<Job>, BuildError> {
        Job::insert()?
            .set(Job::started_at()?, &at)?
            .set_null(Job::finished_at()?)
    }

    pub fn example() {
        let at = Timestamp::parse(b"2024-03-01 05:44:59.123456+05:45").unwrap();
        assert_eq!(at.to_string(), "2024-02-29T23:59:59.123456Z");
        assert_eq!(Timestamp::from_unix_micros(at.unix_micros()), Some(at));
        let _insert = start(at).unwrap();
    }
}
```

Use the default PostgreSQL ISO `DateStyle`. The parser accepts `YYYY-MM-DD`, a space or `T`, `HH:MM:SS`, an optional one to six fractional digits and a required offset. Use `Z` or signed hours with optional minutes and seconds, up to `±15:59:59`. Both the input and UTC year must be in 0001–9999. Infinity, missing offsets, invalid dates and excess precision fail decoding. Use a different type for local civil time.

Equality, ordering, filters and aggregate comparisons all use the instant. For example, `report.having(Job::finished_at()?.max().gt(&cutoff))?` keeps groups whose latest finish was after the cutoff. Bound parameters and display use UTC with six fractional digits. The original offset is discarded. This follows the precision of [Ecto's UTC microsecond type](https://hexdocs.pm/ecto/Ecto.Schema.html#module-the-datetime-types) and the [Active Record UTC default](https://api.rubyonrails.org/classes/ActiveRecord/Timestamp.html).

For a database clock, declare `Kind::Timestamp { default_now: true }` in a migration and omit the field from the insert. Read the generated value from the returned model. PostgreSQL's [CURRENT_TIMESTAMP](https://www.postgresql.org/docs/16/functions-datetime.html#FUNCTIONS-DATETIME-CURRENT) is the transaction start time. Multiple writes can share it. [Notes](../examples/notes) preserves `created_at` through edits. [Dispatch](../examples/dispatch) orders events by version and uses `None` for events that predate time recording. For automatic updates, opt in on the model and supply the [matching schema defaults](#automatic-timestamps).

### Exact decimals

Use `Decimal` for exact PostgreSQL `numeric` data. The [supplier catalog](../crates/db/examples/upserts.rs) stores rates that differ in the eighteenth decimal place. Run `scripts/showcase upserts` to compare the grouped result with independent SQL.

```rust
pub mod invoice {
    use pack_db::{model, validate, BuildError, Decimal, Id, Insert};
    use pack_db::schema::{Column, Kind};

    pub fn amount_column() -> Column {
        Column::new("amount", Kind::FixedDecimal { precision: 7, scale: 2 })
    }

    model! {
        pub struct Line("invoice_lines") {
            pub id: Id,
            #[validate(validate::decimal(7, 2))]
            pub amount: Decimal,
            pub discount: Option<Decimal>,
        }
    }

    pub fn new_line() -> Result<Insert<Line>, BuildError> {
        let amount = Line::amount()?;
        let price = amount.cast(b"149.50").unwrap();
        assert!(amount.cast(b"149.501").is_err());
        Line::insert()?.set(amount, &price)?.set_null(Line::discount()?)
    }
}
```

- `Decimal::parse` accepts up to 8,192 bytes of plain decimal text. Use an optional minus sign, digits and an optional point followed by digits. The parser rejects exponents, nonfinite values, spaces and blank input. Use `Option<Decimal>` for SQL NULL. [Ecto.Type](https://hexdocs.pm/ecto/Ecto.Type.html#cast/2) also rejects nonfinite decimals. Like [Active Record decimals](https://api.rubyonrails.org/classes/ActiveModel/Type/Decimal.html), these fields avoid binary floating-point conversion.
- `validate::decimal(precision, scale)` checks whether the value fits exactly. Precision must be positive and scale cannot exceed it. The rule above allows five whole digits and two fractional digits, so `99999.990` fits and `100000` fails. Extra trailing zeros are harmless. The rule runs on casts, field decoding and assignments.
- Use `Kind::Decimal` for unconstrained `numeric`. Independent SQL writers can store values outside the decoder's supported range. Use `Kind::FixedDecimal { precision, scale }` for finite `numeric(p, s)` with a check against NaN. The schema accepts precision 1–1,000 and scale 0–precision.
- Keep the precision and scale in the model rule and migration aligned. [PostgreSQL](https://www.postgresql.org/docs/16/datatype-numeric.html) rounds direct writes to the declared scale before checking for overflow. For example, a direct write of `149.505` into `numeric(7, 2)` stores `149.51`. The matching model rule rejects that input before sending it. A provider writing directly to the table must validate its own input if rounding would be unacceptable.
- **Equality changed in this preview.** `Decimal` now compares numeric values. Assigning `1.00` over `1.0` leaves the field unchanged. Compare `as_str()` when spelling or scale matters. Display and binding retain the input spelling. After a write, the model reflects the spelling returned by PostgreSQL.
- Decimal `sum()` and `avg()` use the server's result, including its scale. These calculations can exceed the precision or scale of any individual field. They use the same finite 8,192-byte decoder without the field's input rules. `min()` and `max()` keep the field rules. Use SQL for arithmetic.

## Grouped filters

Build a condition on a typed column. Combine conditions with `and`, `or` and `negate`. A reusable scope is a function returning a `Predicate` for one model. The [Dispatch focus view](../examples/dispatch/src/store.rs) uses this rule for both the project board and the cross-project inbox.

```text
let priority = Ticket::priority()?;
let status = Ticket::status()?;
let active = priority.eq(&Priority::High).or(status.eq(&TicketStatus::InProgress))?;
let focus = active.and(status.eq(&TicketStatus::Done).negate())?;
query.filter(focus)?;
```

This reads as `(priority = high OR status = doing) AND NOT (status = done)`. Each `filter` intersects the entire expression with any cursor, search or association filters, regardless of when they were added. Always include the project scope for project-specific reads. The inbox intentionally spans projects.

Use `eq`, `gt`, `lt`, `is_in`, `is_null`, `is_not_null`, `like` or `ilike` on a column. Values are copied into bindings, so the predicate can outlive its inputs. Pass `scope.clone()` to reuse it in another query. A predicate cannot mix record types. Each query checks every referenced column against its projection and accepts up to 64 comparisons and 15 filter bindings across all groups. Adding an invalid group leaves the query unchanged.

SQL negation preserves unknown results. The [books example](../crates/db/examples/migrations.rs) uses `author.eq(&name).negate().or(author.is_null())?` to include books without an author. The negated equality alone excludes them.

## Keyset pages and batch reads

Use `page_by` for one response. The cursor is the last ID the caller has already seen. Pass `None` for the first page. For example, [Dispatch](../examples/dispatch/src/store.rs) loads tickets in ascending order and retains all project and search filters.

```text
let page = Ticket::select(limit)?.page_by(Ticket::id()?, Order::Asc, after)?;
```

Use `batches` for a longer scan. Run `scripts/showcase bulk` for the [inventory example](../crates/db/examples/bulk.rs). The page size bounds each read. The example visits 71 records in pages of 16, 16, 16, 16 and 7.

```text
let mut query = Stock::select(PageLimit::new(16).unwrap())?;
query.eq(&Stock::depot()?, &depot)?;
let mut scan = query.batches(Stock::id()?, Order::Asc, checkpoint)?;

while let Some(rows) = db.next_batch(&mut scan)? {
    process(rows)?;
    save_checkpoint(scan.last_seen())?;
}
```

- Start from an unordered selection. For a single field, use a non-null `Id` or `Uuid` that is stable and unique within the scope. A revision number is unique only within its parent. Enforce uniqueness in the database. Equal keys split by a page boundary can skip rows.
- The continuation is exclusive. Ascending pages use `>` and descending pages use `<`. To resume, rebuild the same selection, including its ownership filters, direction and key. Pass the saved ID as the third argument. Persist it only after successfully processing the entire page. For external effects, make processing safe to repeat if saving the checkpoint fails.
- Each call reads at most one page. A short page ends the scan. An exact multiple needs one final empty read. Further calls after exhaustion execute no SQL. Dropping the cursor stops the scan. It holds the query and position in memory and requires no open server cursor.
- Use `db.next_batch` for independent reads. Other transactions can change later results. For a consistent snapshot use `tx.next_batch` inside [Repeatable Read](#transaction-isolation). Keep that transaction short. Resuming on another connection starts a new snapshot.
- Single-ID batch queries reserve one of 15 filter bindings and one of 64 comparisons for continuation. The key needs a reader, supplied by `model!`. Invalid input fails before I/O. A missing, repeated, out-of-range or out-of-order key in a returned page gives `FetchError::InvalidCursor { row }` with a zero-based position. Invalid pages, decoding failures and driver errors leave the cursor unchanged.

### Composite cursors and worker ranges

Suppose 71 parts belong to the same depot. A page ending after the first 16 cannot resume on the depot alone. Add the stock ID as a tie-breaker. This example sorts by depot ascending and ID descending. After `(2, 90)` it reads smaller IDs in depot 2, then every later depot.

```rust
pub mod audit {
    use pack_db::{model, BuildError, Database, Id, Order, PageLimit, Postgres};

    model! {
        pub struct Stock("stock") {
            pub id: Id,
            pub depot: Id => "depot_id",
        }
    }

    pub fn read(db: &Postgres<'_>, split: (Id, Id), checkpoint: Option<(Id, Id)>)
        -> Result<(), BuildError>
    {
        let page = PageLimit::new(16).unwrap();
        let keys = (Stock::depot()?, Stock::id()?);
        let order = (Order::Asc, Order::Desc);
        let mut scan = Stock::select(page)?.batches_in(keys, order, split.., checkpoint)?;
        while let Some(rows) = db.next_batch(&mut scan).unwrap() {
            // Process all rows successfully before saving this worker's checkpoint.
            let last = rows.last().unwrap();
            assert_eq!(scan.last_seen(), Some((last.depot, last.id)));
        }
        Ok(())
    }
}
```

- Use `page_by(keys, order, checkpoint)` for one page or `batches(keys, order, checkpoint)` for the full remaining scan. A composite key accepts two to eight distinct columns from one model. Generated `Id`, `Uuid`, `Date`, `Time`, `LocalTimestamp`, `Timestamp`, `i64`, `bool` and `Text` fields work, including [nullable fields](#nullable-and-text-cursors). The database order must agree with the order of the decoded values. Use a stable, unique combination and an index matching the filters and ordering.
- Use `batches_in` to divide a scan into `..split` and `split..`. Only the second worker owns the split. A range like `start..=end` includes both endpoints. Bounds follow the declared traversal order, so a descending field can start at a higher value. A checkpoint always excludes the last processed tuple. Reuse the same scope, range and ordering on restart. Keep authorization filters on the selection.
- Each endpoint and each continuation costs up to `2n - 1` filter parameters and comparisons for `n` columns. A two-column range with both endpoints reserves nine of the 15 parameters including the continuation, leaving six for application filters. A batch reserves space for the largest continuation even on the first read. A NULL checkpoint component uses no parameters.
- Run `scripts/showcase bulk` for [the full audit](../crates/db/examples/bulk.rs). It resumes within the first depot, then checks that two adjacent ranges cover the same 72 records in PostgreSQL order. The example collects IDs to verify the test. A worker can process a page at a time.

### Nullable and text cursors

To show a supplier's retired offers first, order by retirement version descending with NULLs last. Active offers all have a NULL version. Continue through them by SKU, then ID to break ties. This uses the [Price model](#projections-and-aggregates) below.

```rust
pub type OfferPosition = (Option<pack_db::Id>, pack_db::Text, pack_db::Id);

pub fn offer_page(supplier: pack_db::Id, after: Option<OfferPosition>)
    -> Result<pack_db::Select<report::Price>, pack_db::BuildError>
{
    use pack_db::{Order, PageLimit};
    use report::Price;

    let mut offers = Price::select(PageLimit::new(2).unwrap())?;
    offers.eq(&Price::supplier()?, &supplier)?;
    offers.page_by(
        (Price::retired()?.optional(), Price::sku()?, Price::id()?),
        (Order::DescNullsLast, Order::Asc, Order::Asc),
        after,
    )
}
```

- Pass `None` for page one. To continue, pass `Some((last.retired, last.sku.clone(), last.id))`. A checkpoint like `Some((None, sku, id))` resumes inside the active offers. Keep the underlying data stable across pages when you need a consistent scan.
- Wrap each nullable key with `optional()` and choose `AscNullsFirst`, `AscNullsLast`, `DescNullsFirst` or `DescNullsLast`. Implicit placement returns `BuildError::MissingNullOrder`. The same key and order work in `batches_in` and `join_per_parent`.
- PostgreSQL text cursor comparisons and sorting use `COLLATE "C"` so the order agrees with Rust byte comparisons even on case-insensitive columns. Use the same collation in a supporting index. Ordinary `order_by` keeps the column's configured collation.
- Positions containing `Text` own their bytes. Generic callers can clone a checkpoint to reuse it. Exhaustive matches on `Order` must handle the four explicit placements. Matches on `BuildError` must account for `MissingNullOrder`.
- Run `scripts/showcase bulk` to see a [stock scan](../crates/db/examples/bulk.rs) resume among unassigned items and compare the full result with a single PostgreSQL sort.

## Streaming inside a transaction

Choose a stream for a single ordered result that can exceed 64 rows. PostgreSQL holds a [forward-only cursor](https://www.postgresql.org/docs/16/sql-declare.html) on the transaction's connection. Use [keyset batches](#keyset-pages-and-batch-reads) when you need a checkpoint to resume on another connection.

Import `StreamingSession` and call `tx.stream_all(selection, visit)` for whole models or `tx.stream_fields(selection, fields, visit)` for a projection. **The selection's page size controls rows per fetch.** Both methods visit the entire filtered scope unless you stop them. All filters, including a starting keyset condition, and the requested order remain in effect.

For example, walk a supplier's [active prices](#projections-and-aggregates) in ID order. Return the first ID that would put the running total over budget. The visitor retains only the running total.

```rust
pub fn over_budget<S: pack_db::StreamingSession>(
    tx: &mut S,
    supplier: pack_db::Id,
    budget_cents: i128,
) -> Result<Option<pack_db::Id>, pack_db::FetchError<S::Error>> {
    use pack_db::{Order, PageLimit};
    use report::Price;
    use std::ops::ControlFlow::{Break, Continue};

    let id = Price::id()?;
    let mut prices = Price::select(PageLimit::new(16).unwrap())?;
    prices.eq(&Price::supplier()?, &supplier)?
        .is_null(&Price::retired()?)?
        .order_by(&id, Order::Asc)?;

    let mut total = 0_i128;
    let result = tx.stream_fields(prices, (id, Price::cents()?), |(id, cents)| {
        total += i128::from(cents);
        if total > budget_cents { Break(id) } else { Continue(()) }
    })?;
    Ok(result.break_value())
}
```

Use `db.transaction(|tx| over_budget(tx, supplier, 10_000))` to run the example. Exhaustion returns `Continue(())` even for an empty selection. `Break(value)` stops delivery immediately. Each fetch buffers up to 64 raw rows, and only visited rows are decoded. PostgreSQL may still need to sort the full result.

- The stream exclusively borrows the transaction. Keep the visitor short. A new statement at Read Committed can see changes committed after the cursor opened. The active cursor keeps its original view.
- The driver closes the cursor before returning a result or a local decoding error. `FetchError::Decode` reports a zero-based position across fetches. A cleanup failure takes precedence. Propagate driver failures. Roll back if Rust catches a visitor panic. Rattle aborts on panic. Return `ControlFlow::Break(value)` to stop a stream cleanly.
- Earlier visits may already have run when an error occurs. Transaction rollback cannot undo external side effects. The driver never retries a visitor. For work that must follow a commit, see [transaction callbacks](#transaction-callbacks).

Run `scripts/showcase bulk` for the [inventory stream](../crates/db/examples/bulk.rs). A second connection adds an item during the scan. A later stream stops partway through a fetch and the same transaction confirms cleanup through `pg_cursors` before writing and committing.

## Projections and aggregates

Use [Active Record style pluck](https://api.rubyonrails.org/classes/ActiveRecord/Calculations.html#method-i-pluck) to retrieve individual values. Like [Ecto select](https://hexdocs.pm/ecto/Ecto.Query.html#select/3), a tuple describes the shape of each result. Choose a single field or a tuple of two to six fields from one model. Nest tuples for larger selections, up to 64 columns. Each field keeps its mapped name, type and declared validation rules. Only selected fields are decoded.

Run `scripts/showcase upserts` for the [supplier catalog](../crates/db/examples/upserts.rs). The first supplier has prices of 50, 80 and 125 cents. The 80-cent price is archived. This excerpt uses just the fields needed for a report.

```rust
pub mod report {
    use pack_db::{model, BuildError, Database, Id, Order, PageLimit, Postgres, Select, Text};

    model! {
        pub struct Price("prices") {
            pub id: Id,
            pub supplier: Id => "supplier_id",
            pub sku: Text(24),
            pub reference: Text(24),
            pub version: Id => "catalog_version",
            pub cents: i64,
            pub retired: Option<Id> => "retired_in",
        }
    }

    fn catalog(supplier: Id) -> Result<Select<Price>, BuildError> {
        let mut query = Price::select(PageLimit::new(2).unwrap())?;
        query.eq(&Price::supplier()?, &supplier)?
            .order_by(&Price::cents()?, Order::Asc)?
            .order_by(&Price::id()?, Order::Asc)?;
        Ok(query)
    }

    pub fn sample(db: &Postgres<'_>) -> Result<(), BuildError> {
        let supplier = Id::new(1).unwrap();
        let fields = (Price::sku()?, Price::cents()?, Price::retired()?.optional());
        let rows: Vec<(Text, i64, Option<Id>)> = db.pluck(catalog(supplier)?, fields).unwrap();
        assert_eq!(rows.len(), 2);
        let subtotal = db.aggregate(catalog(supplier)?, Price::cents()?.sum()).unwrap();
        let summary = (Price::cents()?.sum(), Price::retired()?.count());
        let (total, archived) = db.aggregate_all(catalog(supplier)?, summary).unwrap();
        assert_eq!((subtotal, total, archived), (Some(130), Some(255), 1));
        Ok(())
    }
}
```

- `pluck` keeps the scope, order and page size. Use `.optional()` on a nullable field to receive `Option<T>`. Either kind of nullability mismatch gives `FetchError::Build(BuildError::ProjectionNullability { .. })` before execution.
- `pick` reads the first match in explicit order. `pluck_one` checks uniqueness by requesting up to two rows, even on a one-row page. For a single nullable field, `None` means no match and `Some(None)` means a matching SQL NULL. [Notes](../examples/notes/src/model.rs) checks the projected ID before returning the body.
- `aggregate` uses the ordered, limited input as a subquery, following [Ecto Repo.aggregate](https://hexdocs.pm/ecto/Ecto.Repo.html#aggregate/3). Supply a unique final ordering term for deterministic page membership. `aggregate_all` drops ordering and the limit. Both keep every predicate, including a cursor. A tuple of calculations uses one statement. Separate calls may observe different snapshots.
- Use these methods on `Database` or on an open `Session`. Match query errors in services. The runnable examples use assertions and unwrap to fail on unexpected responses.

| Expression | Output | Empty or all NULL |
| --- | --- | --- |
| `column.count()`, `column.count_distinct()` | `u64` counting present values or distinct present values | `0` |
| `column.min()`, `column.max()` | `Option<T>` for `Id`, `Text`, `Date`, `Time`, `LocalTimestamp`, `Timestamp`, `Decimal` or `i64` | `None` |
| `decimal.sum()`, `decimal.avg()` | `Option<Decimal>` with the server's scale | `None` |
| `integer.sum()` | `Option<i128>` with checked decoding | `None` |
| `integer.avg()` | `Option<Decimal>` with the server's text and scale available through `as_str()` | `None` |

[PostgreSQL](https://www.postgresql.org/docs/16/functions-aggregate.html) skips NULL values in these calculations. Text ordering follows database collation. `Decimal` preserves the server's rounded result, including trailing zeros. Use [numeric equality](#exact-decimals) for values and `as_str()` to compare the representation. For a count including rows with missing values use `db.count` or `db.count_all`.

## Grouped reports

Use `group_by` to calculate totals for each supplier in a single query. Each result pairs a key with one calculation or a tuple of calculations. This follows [Ecto grouping](https://hexdocs.pm/ecto/Ecto.Query.html#group_by/3) and the [Active Record distinction between WHERE and HAVING](https://guides.rubyonrails.org/active_record_querying.html#having-conditions).

Here are the two largest qualifying suppliers from the [catalog above](#projections-and-aggregates), including historical prices. These functions use the same `Price` model. Run `scripts/showcase upserts` for the complete [executable example](../crates/db/examples/upserts.rs).

```rust
pub mod reports {
    use super::report::Price;
    use pack_db::{count_rows, BuildError, Database, Id, Order, PageLimit, Postgres};

    pub fn leaders(db: &Postgres<'_>) -> Result<(), BuildError> {
        let prices = Price::select(PageLimit::new(2).unwrap())?;
        let mut groups = prices.group_by(Price::supplier()?)?;
        groups.having(Price::cents()?.sum().gte(&200))?
            .order_by(Price::cents()?.sum(), Order::Desc)?;

        let metrics = (count_rows(), Price::cents()?.sum());
        let rows = db.grouped(groups, metrics).unwrap();
        assert_eq!(rows[0], (Id::new(1).unwrap(), (3, Some(255))));
        assert_eq!(rows[1], (Id::new(4).unwrap(), (1, Some(250))));
        Ok(())
    }
}
```

The first supplier contributes three prices even with a two-group limit. To report active prices only, call `prices.is_null(&Price::retired()?)?` on a mutable selection **before** grouping.

- `group_by` accepts a projected field or tuple, including nullable keys with `.optional()`. Missing values form a single group for each combination of the other keys. An empty selection yields no groups.
- `count_rows()` counts all rows. `Price::retired()?.count()` counts only rows with a retirement ID. For supplier 1, the group keyed by `None` has two rows, zero retirement IDs and a total of 175 cents.
- Each `having` adds an AND condition. Use `eq`, `gt`, `gte`, `lt` or `lte` on an aggregate. Supply a reference to the underlying result type, for example a `u64` count within signed bigint range, an `i128` sum, or `Decimal::parse(b"84.5").unwrap()` for an average. A NULL aggregate fails these comparisons. Thresholds use bound parameters after the original filters. Together they can use 15 bindings, reserving one for the limit.
- Order the selection by grouping keys only. Use the grouped query to append aggregate ordering. Unspecified keys break ties in ascending order. PostgreSQL applies the page limit last. All filters, including a cursor, still restrict input rows. A row cursor can split a group.
- Keys and calculations together may return up to 64 fields. Repeated grouping keys and invalid orderings fail before the driver runs. The query and its typed results work on both `Database` and `Session`.

For per-parent calculations across an association, see [grouping joined rows](#grouping-joined-rows).

## Window reports

Use `window` to keep every matching row and calculate values across related rows. This report shows each active price, its rank within its supplier, and the sum of that price and the previous one. The [price model](#projections-and-aggregates) stores cents as signed integers.

```rust
pub type RankedPrice = ((pack_db::Id, i64), (u64, Option<i128>));

pub fn price_report(suppliers: &[pack_db::Id])
    -> Result<impl pack_db::SingleQuery<Output = RankedPrice>, pack_db::BuildError>
{
    use pack_db::{FrameBound, FrameMode, Order, PageLimit, Window};
    use report::Price;

    let supplier = Price::supplier()?;
    let cents = Price::cents()?;
    let id = Price::id()?;
    let ranked = Window::new()
        .partition_by(supplier)?
        .order_by(cents, Order::Asc)?;
    let moving = ranked.clone()
        .order_by(id, Order::Asc)?
        .frame(FrameMode::Rows, FrameBound::Preceding(1), FrameBound::CurrentRow)?;

    let mut prices = Price::select(PageLimit::new(20).unwrap())?;
    prices.where_in(&supplier, suppliers)?
        .is_null(&Price::retired()?)?
        .order_by(&supplier, Order::Asc)?
        .order_by(&cents, Order::Asc)?
        .order_by(&id, Order::Asc)?;
    prices.window((supplier, cents), (ranked.rank(), moving.over(cents.sum())))
}
```

Run `db.all(price_report(&suppliers)?)?` or use the same query with `tx.all`. Supply the IDs the caller may read. The returned query owns its window definitions. Each result pairs the requested fields with the calculated values. Filters run before window calculations. The final ordering and page limit run afterward, so a frame can include rows beyond the displayed page.

For prices 50, 50 and 125, ordering only by cents gives ranks 1, 1 and 3. `dense_rank()` gives 1, 1 and 2. `row_number()` gives each row a separate position. Add the ID tie breaker for a stable row order but leave it out when equal prices should share a rank.

| Frame mode | Meaning of the current position |
| --- | --- |
| `Rows` | One row in window order |
| `Groups` | All peers with equal ordering values. Requires an order |
| `Range` | The current peer group for a current-row boundary. Use [range_by](#neighboring-values-and-price-ranges) for distances |

Bounds are inclusive. Use `UnboundedPreceding`, `Preceding(n)`, `CurrentRow`, `Following(n)` or `UnboundedFollowing`. PostgreSQL's [default frame](https://www.postgresql.org/docs/16/functions-window.html) extends through the current row's last peer, or the entire partition without ordering. Use `over(count_rows())` for a count including NULLs. An empty frame returns zero for counts and `None` for sums. PostgreSQL does not support `count_distinct()` over a window.

Window values share the 64-column result limit with the ordinary fields. Each numeric frame offset takes one of the 15 filter bindings every time the expression occurs. Run `scripts/showcase upserts` for [the example with ties, empty frames and a partition change](../crates/db/examples/upserts.rs).

### Neighboring values and price ranges

For each offer, show the previous and next price, the supplier's highest price, and how many offers fall within 30 cents but have a different price. A previous row needs a stable tie-breaker. A price band needs exactly one ordering expression so its distance has a single unit.

```rust
pub type PriceNeighbors = (pack_db::Id, (Option<i64>, Option<i64>, Option<i64>, u64));

pub fn price_neighbors(supplier: pack_db::Id)
    -> Result<impl pack_db::SingleQuery<Output = PriceNeighbors>, pack_db::BuildError>
{
    use pack_db::{count_rows, FrameBound::*, FrameExclusion, FrameMode, Order, PageLimit, Window};
    use report::Price;

    let id = Price::id()?;
    let cents = Price::cents()?;
    let sequence = Window::new()
        .order_by(cents, Order::Asc)?
        .order_by(id, Order::Asc)?
        .frame(FrameMode::Rows, UnboundedPreceding, UnboundedFollowing)?;
    let band = Window::new()
        .range_by(cents, Order::Asc, Preceding(30), Following(30))?
        .exclude(FrameExclusion::Group);

    let mut offers = Price::select(PageLimit::new(20).unwrap())?;
    offers.eq(&Price::supplier()?, &supplier)?
        .is_null(&Price::retired()?)?
        .order_by(&cents, Order::Asc)?
        .order_by(&id, Order::Asc)?;
    offers.window(id, (
        sequence.lag(cents), sequence.lead(cents),
        sequence.last_value(cents), band.over(count_rows()),
    ))
}
```

Run `db.all(price_neighbors(supplier)?)?`. With prices 50, 50, 80 and 125, each offer at 50 counts just the one at 80. The offer at 80 has two and the one at 125 has none.

- `lag` and `lead` move one row within the partition regardless of the frame. Use `lag_by(cents, 2, Some(&0))?` to return zero when there is no second preceding row. A present row with a NULL value still returns `None`. Zero offset selects this row and negative offsets reverse direction. Each default must satisfy the column's validation.
- `first_value`, `last_value` and `nth_value(cents, 2)?` read the frame **after** exclusions. Positions start at one. An empty frame, absent position or NULL field gives `None`. The explicit full frame above makes `last_value` see the end of the partition.
- `FrameExclusion::CurrentRow` removes only this row. `Group` also removes its ordering peers. `Ties` removes the other peers and keeps this row if it belongs to the frame. `NoOthers` keeps the original frame. Calling `exclude` alone uses the default frame.
- Call `range_by` on an unordered window, optionally after `partition_by`. Integer and ID orderings take nonnegative integer distances. A decimal ordering takes an exact `Decimal`. For date and timestamp keys, use `RangeInterval::Months`, `Days`, `Seconds` or `Microseconds`. Time-only keys accept seconds or microseconds. For example, `Preceding(RangeInterval::Days(1))` uses one calendar day. The sort direction determines which values come before or after the current row.
- Each explicit offset, fallback, nth position or distance consumes a binding per occurrence. These values share the 15 filter slots with the scope. Run `scripts/showcase upserts` for [all three exclusions and nullable predecessors](../crates/db/examples/upserts.rs).

## PostgreSQL through a mutual TLS proxy

On Unix, `Postgres::via_mtls_proxy` connects to a trusted local stunnel service through a private Unix socket. The service verifies PostgreSQL's certificate and presents a client certificate for one application role. The database client uses the same models, transaction methods, pool and cancellation API as the loopback examples.

```rust
#[cfg(unix)]
pub fn shipment_worker() -> Result<pack_db::Postgres<'static>, pack_db::postgres::Error> {
    pack_db::Postgres::via_mtls_proxy(
        "/run/pack-db/postgres.sock", "pack", "pack_worker",
    )?.with_pool(2, std::time::Duration::from_secs(1))
}
```

**The Unix socket is a trust boundary.** The local leg carries plaintext. Anyone who can reach the socket can use the proxy's identity. Run a dedicated service per role, keep the socket in an application-owned directory with mode `0700` under a trusted parent, and restrict the client private key to its owner. Never take a socket path from a request. The driver cannot verify the local service's identity or inspect its configuration.

1. Configure PostgreSQL for [certificate authentication](https://www.postgresql.org/docs/16/auth-cert.html). Supply a server certificate with the intended DNS name, trust the client issuer and require `hostssl` with `cert` for the application's database, role and source address. Check the order of the rules and reject unencrypted alternatives. The example's certificate common name matches `pack_worker`.
2. Adapt the [stunnel profile](../crates/db/examples/mtls/stunnel.conf). Set the private socket, destination, server DNS name, CA and client identity paths. Keep `protocol = pgsql`, `verifyChain = yes`, `checkHost` and the TLS minimum. [Server verification](https://www.stunnel.org/auth.html) requires both a trusted issuer and a matching identity. Start stunnel separately.
3. Pass the absolute socket path to the constructor. Connections open on demand. Before application work, each new session must report TLS 1.2 or 1.3 and a client certificate in [`pg_stat_ssl`](https://www.postgresql.org/docs/16/monitoring-stats.html#MONITORING-PG-STAT-SSL-VIEW). This catches a direct plaintext socket. Only stunnel can verify the server name, and only PostgreSQL enforces the certificate-to-role mapping.
4. Keep the proxy pointed at one server for the pool's lifetime. Cancellation opens a separate connection through the same socket. Drain clients and recreate the pool when changing targets or rotating identities. The socket read and write deadlines apply after the Unix connection opens. Local connection backlog waits have no separate deadline.

There is no TCP fallback, password negotiation or in-process TLS. The [structure export tool](#restoring-a-postgresql-structure) requires a loopback connection. Proxy, TLS and PostgreSQL behavior are outside the Rattle proofs.

Run `scripts/test-mtls` as an unprivileged Unix user with Cargo, Bash, Python 3, matching PostgreSQL 16 or 17 server and client tools, OpenSSL 3 and stunnel on PATH. The script uses a fresh private directory, short-lived test certificates, a loopback database and no existing cluster. It checks [a typed insert, reuse and cancellation](../crates/db/examples/mtls/main.rs), rejects the wrong role, missing client certificate, incorrect server name, unrelated CA and plaintext connection, then verifies the surviving row with SQL. The script checks stunnel diagnostics for verification failures. It was tested with stunnel 5.82. To use a separately built Linux Rattle executable on the same host, pass its path as the sole argument.

## Connection pooling

Create one client at service startup. Like [Ecto repositories](https://hexdocs.pm/ecto/Ecto.Repo.html), each configured pool has its own connection limit. [Active Record](https://api.rubyonrails.org/classes/ActiveRecord/ConnectionAdapters/ConnectionPool.html) also exposes a checkout timeout and pool statistics. In `pack_db`, a transaction owns one slot until commit, rollback or drop. Use the transaction for all work inside it. Calling the repository again needs another slot.

```rust
pub fn worker_db() -> Result<pack_db::Postgres<'static>, pack_db::postgres::Error> {
    use pack_db::postgres::PoolOptions;
    use std::time::Duration;

    let pool = PoolOptions::new(4, Duration::from_millis(100))
        .max_waiters(8)
        .idle_timeout(Duration::from_secs(60));
    pack_db::Postgres::new(5432, "pack", "pack_app")?.with_pool_options(pool)
}
```

Here four callers can use connections at once. Eight more can wait for up to 100 ms each. While all twelve places are taken, another request fails immediately with `Error::PoolQueueFull`. An admitted caller that exhausts its wait receives `Error::PoolTimeout`. Both errors occur before any application SQL on that checkout.

- `with_pool(capacity, wait)` creates a new empty pool for the same address, database and role. Choose a capacity from 1 to 64. Connections open on demand. Clone this client to share its capacity across threads. Adding a query log or statement cache preserves the pool.
- Use `with_pool_options` for optional limits. The default has no waiter count limit. With a positive wait, `max_waiters(0)` rejects overflow without queuing. A zero wait always returns `PoolTimeout` when busy. There is no ordering guarantee. The wait budget excludes network time. Socket operations still have their own three-second timeout.
- A positive `idle_timeout` starts one maintenance thread per pool. Its clock starts when a clean socket returns. Even with no traffic, the worker closes expired idle sockets. Checkout also checks age before reuse. The last client or transaction to drop stops the worker. By default there is no worker or idle deadline.
- `db.pool_stats()` returns `None` by default. A pooled client reports capacity, busy slots (including setup and cleanup), idle sockets, waiting callers and cumulative counts for checkout timeouts (`timeouts`), refused waiters (`queue_full`) and idle retirements (`retired`). Include `PoolTimeout` and `PoolQueueFull` in exhaustive matches on driver errors and `QueryOutcome`. The [query log](#counting-and-timing-queries) includes checkout and cleanup time in the operation that incurred it.
- By default, returning a socket requires an idle reply and a successful [DISCARD ALL](https://www.postgresql.org/docs/16/sql-discard.html). This clears settings, prepared statements, temporary tables and session advisory locks. A failed reset closes the socket and preserves the confirmed operation result. Dropping an open transaction closes the connection.
- On reuse the driver sends [Sync](https://www.postgresql.org/docs/16/protocol-flow.html#PROTOCOL-FLOW-EXT-QUERY) and checks the idle state. It replaces a dead connection before sending application SQL. It never replays a query or commit. The two extra round trips for reset and checkout are a tradeoff. Measure before enabling pooling.
- Use one pool per trusted role in a disposable local database. Session reset does not isolate untrusted tenants or clear arbitrary extension state. Limit worker concurrency separately.

[Notes](../examples/notes/src/main.rs) and [Dispatch](../examples/dispatch/src/main.rs) each handle one request at a time and reuse a single connection. Dispatch releases its connection after a minute of inactivity. Notes uses the basic pool without a timer. Their migration commands use separate clients. Run `scripts/showcase locks` for [two competing workers](../crates/db/examples/locks.rs) sharing a pool. It checks overflow, watches an idle session disappear from `pg_stat_activity` and confirms the active transaction keeps its original backend.

## Reusing prepared statements

If an import runs the same generated SQL many times in one transaction, enable a small statement cache on its client. The original client keeps its settings. A capacity of zero, the default, uses unnamed statements. Values from 1 through 64 set the maximum number of named statements on each transaction connection.

```rust
pub fn import_many<M: pack_db::Model>(
    db: &pack_db::Postgres<'_>,
    rows: Vec<pack_db::Insert<M>>,
) -> pack_db::BulkResult<pack_db::postgres::Error> {
    use pack_db::Database;
    let imports = db.with_statement_cache(2).unwrap();
    imports.insert_all(rows)
}
```

Run `scripts/showcase bulk` for the [inventory import](../crates/db/examples/bulk.rs). Each stock item needs three bindings. The 16-binding limit gives 14 batches of five items and one final row. PostgreSQL's [session counters](https://www.postgresql.org/docs/16/view-pg-prepared-statements.html) confirm 15 executions across **two prepared INSERTs**. Reading the counts for two depots reuses one SELECT with different depot IDs. The second transaction starts with an empty cache.

- Generated transactional reads, inserts, updates and deletes use exact SQL text as the key. Every execution binds fresh parameters, including SQL NULL. Returning records, affected counts and result limits are checked on every call. The cache holds SQL and internal statement names only. Keep data in bindings.
- A hit skips Parse. On eviction, the driver closes the least recently used statement before parsing the new SQL in the same [protocol exchange](https://www.postgresql.org/docs/16/protocol-flow.html#PROTOCOL-FLOW-EXT-QUERY). Every execution still makes a round trip. The [query log](#counting-and-timing-queries) records one event per operation. Prefer a single set-based query when possible.
- Static `query` calls, cursors, EXPLAIN and transaction controls bypass the cache. Standalone reads use unnamed statements. With `with_statement_cache`, commit, rollback and disconnect discard the cache, even with pooling. To retain statements on the same socket, [opt in on a pooled client](#reusing-statements-across-transactions).
- Keep the schema, role and search path stable during a cached transaction. A rejected statement invalidates its cache entry. A [savepoint](#savepoints) can recover an ordinary rejection. The driver closes the uncertain statement name before reusing its slot. It never retries a rejected write automatically.

[Ecto's PostgreSQL adapter](https://hexdocs.pm/ecto_sql/Ecto.Adapters.Postgres.html) offers named and unnamed preparation. [Active Record](https://guides.rubyonrails.org/configuring.html#configuring-a-postgresql-database) limits the number of prepared statements per connection. Choose a capacity that fits the recurring SQL in one transaction and measure your workload before enabling it broadly.

### Reusing statements across transactions

Use `with_pooled_statement_cache` when separate transactions repeatedly generate the same SQL on a stable schema. The [inventory example](../crates/db/examples/bulk.rs) counts stock in two depots and rebinds the same insert with a different depot and aisle after a rollback.

```rust
pub fn inventory_workers<'a>(
    db: &pack_db::Postgres<'a>,
) -> Result<pack_db::Postgres<'a>, pack_db::postgres::Error> {
    db.with_pool(2, std::time::Duration::from_secs(1))?
        .with_pooled_statement_cache(8)
}
```

Each physical connection keeps its own 1 to 64 most recently used statements. Two connections with eight slots each can retain up to 16 statements in total. Keep values in bind parameters. Use a single trusted application role, keep schema resolution stable and replace the pool after schema changes. PostgreSQL can [replan statements](https://www.postgresql.org/docs/16/sql-prepare.html) and reject queries after result types change.

- After a confirmed commit or rollback, the driver resets settings, session authorization, cursors, listeners, advisory locks, temporary objects and sequence state. It checks the names and SQL of every retained protocol statement against the server. Any failed reset or mismatch retires the socket. The original transaction result stands.
- An empty cache or a slot still invalidated by a rejected statement triggers `DISCARD ALL`. Standalone operations, a different capacity or a client without this opt-in clear retained names before their first command. Calling `with_statement_cache` on the derived client restores transaction-only behavior.
- Reuse avoids parsing, but cleanup and checking the server catalog take time. For short transactions those costs can exceed the savings. Leave caching off until you measure your own workload.

Run `PACK_DB_BENCH=1 scripts/showcase bulk` to compare unnamed, transaction-only and pooled statements on a disposable database. The benchmark rotates through three single-connection pools. Each transaction counts both depots and commits. Each mode warms up for 10 transactions and reports median and 95th percentile latency for the next 100, including checkout and cleanup. PostgreSQL must confirm 220 uses of one statement on the pooled client. Compare repeated runs on the same machine and server version. Timing has no pass threshold.

## Counting and timing queries

Use `Postgres::with_query_log` to find extra round trips without logging SQL. It returns a client with the same connection settings. Only calls made through that client and the transactions it opens contribute events. A fresh log per test or request keeps unrelated traffic out of your counts.

For example, use the [Dispatch models](#writing-through-a-has-many-association) below to load a page of projects with their tickets. An empty page needs one SELECT. With projects present the second SELECT fetches the matching children together. This test catches an accidental query per project.

```rust
pub fn check_board_queries(db: &pack_db::Postgres<'_>) {
    use pack_db::postgres::{QueryKind, QueryLog, QueryOutcome};
    use pack_db::{Database, PageLimit};
    use ticket_changes::{Project, Ticket};

    let log = QueryLog::new(8).unwrap();
    let observed = db.with_query_log(&log);
    let limit = PageLimit::new(10).unwrap();
    let board = Project::select(limit).unwrap()
        .preload(Project::tickets().unwrap(), Ticket::select(limit).unwrap());
    let projects = observed.all(board).unwrap();

    let batch = log.drain();
    assert_eq!(batch.dropped, 0);
    assert_eq!(batch.events.len(), if projects.is_empty() { 1 } else { 2 });
    for event in batch.events {
        assert_eq!(event.kind, QueryKind::Select);
        assert_eq!(event.outcome, QueryOutcome::Success);
        println!("{:?} rows in {:?}", event.rows, event.elapsed);
    }
}
```

The log retains the newest 1–4096 events, depending on the capacity you choose. Clones share one buffer. `drain()` takes all retained events in recording order and resets the overwrite count. Check `dropped` before relying on a count or reconstructing a transaction.

| Event field | What it measures |
| --- | --- |
| `kind` | One logical driver operation. Generated reads and writes have distinct kinds. Static SQL uses `Statement`. A standalone SELECT includes its internal read-only transaction. A cursor records one `Stream` across fetches. |
| `transaction` | A log-local number shared by an explicit transaction's BEGIN, statements, savepoint operations and final command. Standalone operations use `None`. Numbers continue across drains. |
| `elapsed` | Time after local validation through driver completion, including connection setup when needed. Stream timing includes visitor time. |
| `rows` | Rows returned, rows visited for a stream, or affected rows for bulk writes without RETURNING. Controls, plans and failed calls have no count. |
| `outcome` | A driver result such as `Success`, `Constraint(Unique)` or `UnknownOutcome`. Check the application's result for model decoding, validation and final commit status. |

The recorder collects no SQL, bindings, row values, connection details, object names or server messages. Keep timings and counts private too. Calls rejected before driver execution, panics and implicit cleanup on disconnect do not produce completion events. A missing commit event cannot establish rollback. The log is for diagnostics and tests.

Run `scripts/showcase migrations` to [count two SELECTs](../crates/db/examples/migrations.rs) in a preload that reuses each parent. Run `scripts/showcase notes` to [group a failed insert with its rollback](../crates/db/examples/transaction.rs). See also [Ecto telemetry](https://hexdocs.pm/ecto/Ecto.Repo.html#module-telemetry-events) and [Active Record instrumentation](https://guides.rubyonrails.org/active_support_instrumentation.html#sql-active-record).

## Inspecting a query plan

On PostgreSQL 16 or later, use `db.explain(query)` to see how the planner expects to read the data. For example, check which scans feed the [price window report](#window-reports) before deciding whether to add an index.

```rust
pub fn inspect_prices(
    db: &pack_db::Postgres<'_>,
    suppliers: &[pack_db::Id],
) -> Result<pack_db::QueryPlan, pack_db::ExplainError> {
    let plan = db.explain(price_report(suppliers)?)?;
    for node in plan.nodes() {
        if let Some(table) = &node.relation {
            println!("{table} via {:?}, estimated row count {}", node.kind, node.rows);
        }
    }
    Ok(plan)
}
```

The return value is the root of a tree. Follow `children` for the structure or use `nodes()` to walk it in pre-order. Each node includes its operation, estimated output rows, average row width in bytes, startup and total cost, and any relation or index name. PostgreSQL uses [relative cost units](https://www.postgresql.org/docs/16/using-explain.html). A sequential scan can be the cheapest choice for a small table.

- `db.explain` opens a read-only session. `tx.explain` uses the current transaction's catalog and planner settings. Both send [EXPLAIN (GENERIC_PLAN, FORMAT JSON)](https://www.postgresql.org/docs/16/sql-explain.html) with placeholders. The inspected SELECT never runs. There is no ANALYZE option.
- **Bound values stay in the client.** Estimates ignore the actual filter values and page size. A query planned with specific values may use a different index. The typed result omits SQL, filters and other expressions. Catalog names remain visible, so treat plans as schema information.
- Pass a `SingleQuery` such as a selection, projection, association join, window, set operation or common table expression. If a helper returns `impl ReadQuery`, expose `impl SingleQuery` when it builds one statement. Multi-query preloads depend on parent data and are excluded.
- The statement including its prefix must fit 8192 bytes. The typed decoder accepts one JSON document up to 8192 bytes and 32 levels of nesting. Oversized documents return `ExplainError::PlanTooLarge`. Invalid structures return `InvalidPlan`. A server response beyond the driver's frame limit fails at the wire layer.

Run `scripts/showcase upserts` for the [supplier catalog](../crates/db/examples/upserts.rs). It changes both the supplier and SKU while keeping the same projected query and checks that both sessions see the same generic plan.

## Distinct values and first matches

Use `distinct` to return each projected value or tuple once. To choose a particular row per key, use [PostgreSQL DISTINCT ON](https://www.postgresql.org/docs/16/sql-select.html#SQL-DISTINCT). Apply either modifier after setting filters and ordering. Pass the resulting `Pluck` to `db.pluck` or `tx.pluck`. The query limit applies after deduplication.

```rust
pub fn best_prices(db: &pack_db::Postgres<'_>) -> Result<(), pack_db::BuildError> {
    use report::Price;
    use pack_db::{Database, Order, PageLimit, Text};

    let two = PageLimit::new(2).unwrap();
    let skus: Vec<Text> = db.pluck(Price::select(two)?.distinct(), Price::sku()?).unwrap();
    assert_eq!(skus.len(), 2);

    let mut active = Price::select(two)?;
    active.is_null(&Price::retired()?)?
        .order_by(&Price::sku()?, Order::Asc)?
        .order_by(&Price::cents()?, Order::Asc)?
        .order_by(&Price::id()?, Order::Asc)?;
    let fields = (Price::sku()?, Price::supplier()?, Price::cents()?);
    let rows = db.pluck(active.distinct_on(Price::sku()?)?, fields).unwrap();
    assert_eq!(rows[0].2, 125);
    assert_eq!(rows[1].2, 200);
    Ok(())
}
```

Ordinary `distinct` requires that ordered fields appear in the projection. Unordered projected fields complete the ordering in ascending order. With `distinct_on`, start the ordering with every key in declaration order, then add at least one other column to select a winner. Finish with a unique tie breaker such as the primary key. The builder checks the prefix and presence of a precedence column. Only the application knows which combinations are unique. The key may be absent from the returned fields. The example picks the cheapest active quote for each SKU and excludes the archived 80-cent bolt.

## Counts and single records

Run `scripts/showcase bulk` for the [inventory example](../crates/db/examples/bulk.rs). The northern depot has 71 records. The `inventory` function returns a fresh query filtered by depot, ordered by the unique SKU and limited to ten rows.

```text
let page_size = db.count(inventory(north)?)?;      // 10
let total = db.count_all(inventory(north)?)?;     // 71
let present = db.exists(inventory(north)?)?;      // true
let earliest = db.first(inventory(north)?)?;
let latest = db.last(inventory(north)?)?;
```

These five methods work on both `Database` and `Session`. Each executes one statement and returns at most one row. Separate calls can observe different snapshots.

- `count` returns the number of rows the page would contain, including the effect of its limit. `count_all` removes the limit. Both retain every filter, including a keyset cursor. For the total across pages, start from a query without a cursor. Counts are unsigned 64-bit integers and an empty selection counts as zero.
- `exists` returns a boolean using SQL EXISTS. [Notes](../examples/notes/src/model.rs) and [Dispatch](../examples/dispatch/src/store.rs) check for a match after a conditional update affects zero rows. The check runs in the same transaction and retains the ticket's project filter. A concurrent change between statements can affect that diagnosis.
- `first` and `last` return an optional record across the full filtered range. Both replace the page limit with one. `last` reverses every ordering term. For a deterministic answer include a unique key as the final term. Missing ordering returns `FetchError::MissingOrder` before execution. Use `db.optional` for a lookup that should reject a second matching row.

Counts and existence checks validate one non-NULL scalar without decoding models. A missing response row is `FetchError::MissingScalar`. A malformed field is a decode failure. Counting many matches can still require a scan.

## Text search

Use `LikePattern::Contains` for search boxes. For example, the [Dispatch store](../examples/dispatch/src/store.rs) searches ticket titles while keeping the same filters, cursor and association scope.

```text
let mut query = Ticket::select(limit)?;
query.ilike(&Ticket::title()?, LikePattern::Contains(&term))?;
```

Both `like` and PostgreSQL `ilike` take a text column and one pattern. Use `like` for case-sensitive matches and `ilike` for case-insensitive matches under the database locale. The input is a validated `Text`. A NULL column never matches.

| Pattern for input `50%` | What matches |
| --- | --- |
| `Literal` | Exactly `50%` |
| `StartsWith` | `50% complete` |
| `EndsWith` | `Save 50%` |
| `Contains` | `Save 50% today` |
| `Wildcards` | Anything starting with `50`, including `500` |

Only `Wildcards` interprets `%` as any sequence and `_` as one character. The builder uses a fixed `ESCAPE '!'` clause. Exclamation marks and backslashes in input always match themselves. Each pattern occupies one binding. The builder rejects patterns over 8192 bytes after escaping and adding wildcards. A result limit bounds rows returned. Substring matching may still scan the table.

## Typed writes and associations

[Notes](../examples/notes/src/model.rs) declares both directions of a relationship in one line.

```text
associations! { pub has_many Note::revisions(id) => Revision::owner(note); }
```

Here both fields are required `Id` values. See [UUID keys and relationships](#uuid-keys-and-relationships) for a UUID owner. The child field `note` maps to `note_id` in PostgreSQL. `Note::revisions()?` describes a `HasMany` relationship. Pass it to `db.children` or `db.children_many` with a bounded query. `Revision::owner()?` supplies the inverse `BelongsTo` for `db.parents`. No accessor opens a connection. Batched reads share a page limit across the result. The migration owns foreign keys and indexes.

```text
let create = Note::insert()?.set(Note::body()?, &body)?;
let note = db.insert(create)?;
let edit = Note::identity()?.update(id)?
    .expect_version(expected)?
    .set(Note::body()?, &replacement)?;
let changed = db.update(edit)?;
```

Use `Database` for a single write. For a note and its revision, use [named transaction steps](#named-transaction-steps) or `db.transaction` with `WriteSession` in scope and call `tx.insert` or `tx.update`. Propagate every error out of the callback so decoding or business validation failures roll back both records. See [the full flow](../examples/notes/src/model.rs) for error conversion.

- `set` binds the declared value type and applies the field's text length and predicate. Omit a field to use its database default on insert or leave it unchanged on update. Use `set_null` for an explicit NULL on a nullable field. Keep input allowlists in your application.
- `set_from` inserts a matching parent key with a single INSERT … SELECT. Supply a unique source key. No matching parent or a skipped `on_conflict_do_nothing` insert returns `Ok(None)`.
- Start every update with an equality, normally the primary key. `filter` adds another required equality. `optimistic_lock` compares and increments a positive version in one UPDATE. No match returns `Ok(None)`. Use [checked writes](#checked-writes) when callers need to distinguish a missing record from a conflict.
- `statement()` previews PostgreSQL SQL and its separate bindings offline. Avoid logging bindings. Writes reject implicit empty changes, duplicate assignments and more than 16 bindings including conditions. RETURNING follows the model projection. A second row aborts the PostgreSQL connection and surfaces the operation and rollback errors. Use a unique scope even with this safeguard.

### Declaring a lock version

Mark one required `Id` with `#[lock_version]` to prevent stale updates and deletes. [Notes](../examples/notes/src/model.rs) and [Dispatch](../examples/dispatch/src/store.rs) both use a column named `version`. To map a different name, write `#[lock_version] pub revision: Id => "row_version",`. The declaration changes how the client builds writes. The [migration](../examples/notes/src/schema.rs) supplies a positive default with `BigInt::new().positive().default_value(1)`.

- **On insert** omit the counter. Read its value from the returned record.
- **For a request** pass the version the caller saw to `expect_version`. An update compares and increments that counter in one statement. A delete compares it and returns the removed row with its original version.
- **For a [loaded record](#tracking-edits-to-a-loaded-record)** the editor uses the original counter. An unchanged edit sends no statement and leaves the version alone.

An equality filter alone cannot authorize a versioned write. A missing lock or a lock on another field returns `BuildError::VersionRequired`. This applies to bulk updates and deletes as well. Replacement upserts cannot check the caller's version and are rejected. `ON CONFLICT DO NOTHING` remains available.

Models without the attribute can still select a counter per write with `optimistic_lock(column, expected)`. Calling `expect_version` on such a model returns `BuildError::NoLockVersion`. Keep the attribute off history rows whose version is part of the inserted identity.

### Checked writes

[Dispatch](../examples/dispatch/src/store.rs) moves a ticket only when the project, ticket, prior state and version all match. A ticket on another board should look missing. A stale edit on the right board should report a conflict.

```text
let change = Ticket::on_board()?.update((project, id))?
    .guard(Ticket::status()?, &prior)?
    .expect_version(expected)?
    .set(Ticket::status()?, &next)?;
let ticket = match tx.update_checked(change)? {
    WriteOutcome::Applied(ticket) => ticket,
    WriteOutcome::Missing => return Err(Problem::Missing),
    WriteOutcome::Conflict => return Err(Problem::Conflict),
};
```

Keep ownership and visibility in the key or an ordinary `filter`. Reserve `guard` for a state that may legitimately change. Both constrain the write. If the write returns no row, `update_checked` and `delete_checked` handle the result as follows.

| Conditions | Follow-up | Result |
| --- | --- | --- |
| Key and ordinary filters only | None | `Missing` |
| Guard or optimistic lock | One `SELECT EXISTS` with the complete key and every ordinary filter | `Conflict` if visible, otherwise `Missing` |

A successful write returns `Applied(row)` immediately. A failed lookup returns `WriteError::Lookup`. The library never retries the write. The read uses the same transaction. At [Read Committed](https://www.postgresql.org/docs/16/transaction-iso.html), a concurrent commit can change what is visible between statements. A conflict describes the visible scope at that read and cannot identify which precondition failed.

Use `Database` for a standalone checked write and `WriteSession` inside a transaction. Both `Missing` and `Conflict` are successful Rust results. Return an error from the callback to roll back earlier changes or stop a plan before it appends history, as [Notes](../examples/notes/src/model.rs) does.

### Writing through a has-many association

The same relationship can build a write. Pick the method based on what you know about the parent. Each method builds a statement locally. Submit it with `tx.insert`, `tx.update` or `tx.delete` inside the transaction.

| Input | Builder | What happens at execution |
| --- | --- | --- |
| Loaded parent | `Note::revisions()?.insert(&note)?` | Binds the note's key without reading it again. A foreign key constraint catches a deleted parent. |
| Loaded parent and local child ID | `Note::revisions()?.insert_with_key(&note, &Revision::identity()?, note.version)?` | Binds the owner and version from the loaded note and protects both columns. |
| Unique parent key | `Project::tickets()?.insert_by_key(project)?` | Copies the matching key with one INSERT … SELECT. A missing project yields `Ok(None)`. |
| Parent key and child key | `Project::tickets()?.update_by_key(project, Ticket::id()?, &id)?` | Checks both keys in one UPDATE. A ticket outside the project yields `Ok(None)`. |
| Parent key and child key | `Member::books()?.delete_by_key(member, Book::id()?, &id)?` | Deletes the book only if the member still holds it. To return the book to the shelf, clear its holder in a separate book update instead. |

[Notes](../examples/notes/src/model.rs) appends a revision to the note returned by the write. [Dispatch](../examples/dispatch/src/store.rs) checks both status and version before moving a ticket, then appends an activity to the returned ticket. Run `cargo run --example models` to inspect [the generated SQL](../crates/db/examples/models.rs) offline.

```rust
pub mod ticket_changes {
    use pack_db::{
        associations, model, BuildError, Id, Insert, Text, Update,
        WriteError, WriteOutcome, WriteSession,
    };

    model! { pub struct Project("projects") { pub id: Id } }
    model! {
        pub struct Ticket("tickets") {
            pub id: Id,
            pub project: Id => "project_id",
            pub title: Text(128),
            #[lock_version]
            pub version: Id,
        }
    }
    associations! { pub has_many Project::tickets(id) => Ticket::owner(project); }

    pub fn new_ticket(project: &Project, title: &Text) -> Result<Insert<Ticket>, BuildError> {
        Project::tickets()?.insert(project)?.set(Ticket::title()?, title)
    }

    pub fn rename(project: Id, ticket: Id, version: Id, title: &Text)
        -> Result<Update<Ticket>, BuildError>
    {
        Project::tickets()?
            .update_by_key(project, Ticket::id()?, &ticket)?
            .expect_version(version)?
            .set(Ticket::title()?, title)
    }

    pub fn rename_in<S: WriteSession>(
        tx: &mut S, project: Id, ticket: Id, version: Id, title: &Text,
    ) -> Result<WriteOutcome<Ticket>, WriteError<S::Error>> {
        tx.update_checked(rename(project, ticket, version, title)?)
    }
}
```

- Choose a child key unique within the parent. Authorize access to that parent in your application. The association supplies the key. Add a foreign key constraint in the migration to enforce referential integrity.
- These builders protect every column in the declared parent link. `update_by_key` also protects the child key used to find the row. Trying to assign or reset one of these keys through the association returns `BuildError::ProtectedColumn`. To renumber a child, use an explicit model update scoped by the old child key and every owner column.
- Conflict targets must include every protected column, including for find-or-create. A target that omits one returns `BuildError::ProtectedColumn` before execution.
- Use `insert(&parent)` for a batch of known parents. Like `set_from`, `insert_by_key` is for a single insert and cannot be combined with find-or-create.

## Nested changesets

Run `scripts/showcase nested` for a [playlist editor](../crates/db/examples/nested.rs). A single submission renames a playlist, adds a track, changes another title and keeps an omitted track. The application decides which fields callers may edit. The association routes each child by ID and supplies the playlist ID.

```rust
pub mod playlists {
    use pack_db::{
        associations, cast, model, Database, Id, NestedChangeset, NestedError, NestedResult,
        PageLimit, Text, WithChildren, WriteSession,
    };

    model! { pub struct Playlist("playlists") { pub id: Id, pub name: Text(32) } }
    model! {
        pub struct Track("tracks") {
            pub id: Id,
            pub playlist: Option<Id> => "playlist_id",
            pub title: Text(48),
        }
    }
    associations! { pub has_many Playlist::tracks(id) => Track::owner(playlist?); }

    pub type Edit = NestedChangeset<Playlist, Track, Text, Text, Option<Id>>;

    pub fn edit(
        current: Option<&WithChildren<Playlist, Track>>,
        fields: &[(&str, &str)],
        tracks: &[Vec<(&str, &str)>],
    ) -> Result<Edit, Vec<NestedError>> {
        let scope = Playlist::tracks().unwrap()
            .nested(Track::id().unwrap(), PageLimit::new(8).unwrap()).unwrap();
        let parent = cast!(Playlist { name }, fields => name);
        scope.cast(current, parent, tracks, |row| cast!(Track { title }, row => title))
    }

    pub fn save<D: Database>(db: &D, changes: Edit) -> NestedResult<Playlist, Track, D::Error>
    where D::Tx: WriteSession {
        changes.save(db,
            |write, name| write.set(Playlist::name()?, &name),
            |write, title| write.set(Track::title()?, &title),
        )
    }
}
```

Pass `None` to create a playlist with new tracks. For updates, authorize the playlist and [preload](#nested-preloads) the tracks the caller may edit. Supply that trusted result as `Some(&current)`. A filtered page limits edits to the children on that page. Never build this snapshot from request data. Use a unique parent key, a non-null child identity unique within its parent and a database foreign key. Inserts rely on database-generated identities.

| Submitted track | Effect |
| --- | --- |
| Only a title | Insert a track under the saved playlist. |
| A title and the ID of a loaded track | Update by both track ID and playlist ID. |
| Empty, malformed, repeated or unrelated ID | Reject the entire submission. An ID on a new playlist also fails. |
| A playlist ID or an unknown field | Reject the submission. Only the declared identity field is removed before `cast!` checks the other fields. |
| A track omitted from the submission | Leave it unchanged. An empty collection saves only the parent. |

**Before writing**, `cast` collects parent errors first, then child errors in input order. For example, `NestedError::Child { index: 1, error }` belongs to the second track. Use `error.field` and `error.code.key()` to render the message. The limit applies to the submitted rows. The example accepts up to eight and rejects a ninth before invoking the child callback. Each row accepts at most 64 decoded pairs including the ID. A wider row returns an indexed form error before the child callback. A loaded snapshot supports up to 64 records. A successful changeset exposes `parent()` and `children()` for offline inspection.

**During saving**, each builder requires explicit assignments. Call `set_null` to clear a nullable field and `constraint` to map an immediate rejection to a field. The result contains the saved parent and its inserted and updated children, in input order. Reload for the full playlist. A moved or deleted track yields `NestedWriteError::ChildMismatch`. A failed child statement carries its index and `WriteError`. Either aborts the transaction. Ownership checks alone do not detect concurrent title edits under the same owner.

Use `changes.apply(tx, ...)` inside a [transaction plan](#named-transaction-steps) and propagate its error so earlier steps roll back. With `save`, handle begin, failed rollback and uncertain commit separately through `TransactionError`. There is no automatic retry.

### Nested writes with UUID keys

The [album editor](../crates/db/examples/nested.rs) saves an album and its credits in the same transaction. Both tables have generated UUID primary keys. The optional `album_id` lets a credit be unlinked without deleting it.

```rust
pub mod album_credits {
    use pack_db::{associations, cast, model, BuildError, Nested, NestedCast, NestedChangeset,
                  PageLimit, Text, Uuid, WithChildren};

    model! { pub struct Album("albums") { pub id: Uuid, pub name: Text(32) } }
    model! {
        pub struct Credit("credits") {
            pub id: Uuid,
            pub album: Option<Uuid> => "album_id",
            pub role: Text(32),
        }
    }
    associations! { pub has_many Album::credits(id: Uuid) => Credit::owner(album?); }

    pub type Draft = NestedChangeset<Album, Credit, Text, Text, Option<Uuid>, Uuid>;

    pub fn editor(limit: PageLimit) -> Result<Nested<Album, Credit, Option<Uuid>, Uuid>, BuildError> {
        Ok(Album::credits()?.nested(Credit::id()?, limit)?.allow_unlink())
    }

    pub fn edit(scope: Nested<Album, Credit, Option<Uuid>, Uuid>,
                current: &WithChildren<Album, Credit>, name: &str,
                rows: &[Vec<(&str, &str)>]) -> NestedCast<Draft> {
        let parent = cast!(Album { name }, &[("name", name)] => name);
        scope.cast(Some(current), parent, rows, |fields| cast!(Credit { role }, fields => role))
    }
}
```

The last two type arguments describe the child's foreign key and its own identity, respectively. They default to `Id` and can differ. The child identity must be non-null. In this example `ChildChange<Text, Uuid>::id()` returns an optional UUID. As with the playlist, save the draft with explicit parent and child assignments.

Only load credits the caller may change. A submitted UUID must match a credit in that snapshot. Two spellings of the same UUID count as a duplicate. Updates also match the album in SQL so a credit moved after validation cannot be changed by the old owner. Run `scripts/showcase nested` to verify that a duplicate role rolls back the parent rename and earlier credit edit.

### Nested writes with composite owners

The [set list example](../crates/db/examples/nested.rs) has two organizations with the same list number. A song must keep its organization even after the editor removes it from the list. Supply the authorized organization and list number separately from the submitted fields.

```rust
pub mod concerts {
    use pack_db::{
        associations, cast, model, BuildError, CompositeNested, CompositeNestedChangeset,
        Database, Id, NestedCast, NestedResult, PageLimit, Text, WithChildren, WriteSession,
    };

    model! {
        pub struct SetList("set_lists") { pub org: Id, pub number: Id, pub name: Text(32) }
    }
    model! {
        pub struct Song("songs") {
            pub id: Id,
            pub org: Id => "org_id",
            pub list: Option<Id> => "list_number",
            pub title: Text(32),
        }
    }
    associations! {
        pub has_many SetList::songs(org, number) => Song::owner(org, list?);
    }

    pub type Editor = CompositeNested<SetList, Song, Id, Option<Id>>;
    pub type Edit = CompositeNestedChangeset<SetList, Song, Text, Text, Id, Option<Id>>;

    pub fn editor(owner: (Id, Id), limit: PageLimit) -> Result<Editor, BuildError> {
        Ok(SetList::songs()?.nested(owner, Song::id()?, limit)?.allow_unlink())
    }

    pub fn edit(scope: Editor, current: Option<&WithChildren<SetList, Song>>,
                name: &str, rows: &[Vec<(&str, &str)>]) -> NestedCast<Edit> {
        let parent = cast!(SetList { name }, &[("name", name)] => name);
        scope.cast(current, parent, rows, |pairs| cast!(Song { title }, pairs => title))
    }

    pub fn save<D: Database>(db: &D, draft: Edit) -> NestedResult<SetList, Song, D::Error>
    where D::Tx: WriteSession {
        draft.save(db, |write, name| write.set(SetList::name()?, &name),
            |write, title| write.set(Song::title()?, &title))
    }
}
```

Pass `None` to create a list with the supplied pair. To edit, pass `Some(&loaded)` with an authorized snapshot. The cast checks the list's identity and every child link, including children omitted from the submission. The database assigns new song IDs. The assignment callbacks cannot change either owner column or the generated song ID.

Each update, delete and unlink matches the song ID **and both owner columns**. A stale operation rolls back the entire save. Use `allow_delete()` separately when an editor can also delete a song. An absent link produces `None` from `Song::owner()?.select(&song)?`, so callers can skip the database. A present pair that fails to resolve in a batch is a missing-parent error.

| Child declaration | PostgreSQL constraint | Effect of unlink |
| --- | --- | --- |
| `owner(org, list)` | Both fields required | Unlink unavailable |
| `owner(org, list?)` | Required organization and nullable list, default `MATCH SIMPLE` | Keep the organization, clear the list |
| `owner(org?, list?)` | Two nullable fields and `MATCH FULL` | Clear both together |

Place the required column first when only one component is nullable. The question marks must match the model. Add the [foreign key constraint](#adding-a-foreign-key-to-existing-rows) in the migration. PostgreSQL's default matching permits a half-filled nullable pair. `MATCH FULL` rejects it even for direct SQL writers. Inverse loads also reject a half-filled full pair with `BuildError::PartialKey`. Run `scripts/showcase nested` to exercise both unlink policies and recovery from a stale edit.

### Unlinking part of a composite key

A recording belongs to an organization even when it has no take. In the [recordings example](../crates/db/examples/nested.rs), the organization stays required. The list and take are both optional and must be cleared together.

```rust
pub mod recordings {
    use super::recording::Take;
    use pack_db::{associations, model, BuildError, Id, KeyedNested, PageLimit, Text};

    model! {
        pub struct Recording("recordings") {
            pub id: Id, pub org: Id, pub list: Option<Id>,
            pub take: Option<Id> => "take_no", pub title: Text(32),
        }
    }
    associations! {
        pub has_many Take::recordings(org, list, number)
            => Recording::performance(org, list?, take?);
    }

    pub type Editor = KeyedNested<Take, Recording, (Id, Id, Option<Id>)>;

    pub fn editor(take: &Take, limit: PageLimit) -> Result<Editor, BuildError> {
        let key = (take.org, take.list, take.number);
        Ok(Take::recordings()?.nested(key, Recording::id()?, limit)?.allow_unlink())
    }
}
```

The declaration can have two to eight fields. Mark every nullable field with `?` and place them after the required fields. In an explicit `KeyedNested` or `KeyedNestedChangeset` type, wrap only the last key type in `Option` to indicate an optional lookup. The model determines which columns clear. Pass a complete, authorized tuple to `nested` in either case.

Use a foreign key on `(org, list, take_no)` with [PostgreSQL’s default matching](https://www.postgresql.org/docs/16/ddl-constraints.html#DDL-CONSTRAINTS-FK) and add `CHECK ((list IS NULL) = (take_no IS NULL))`. For a longer nullable suffix, require either all of those fields to be null or all of them to be present. Use `MATCH FULL` when every field is nullable. A half-filled suffix produces `BuildError::PartialKey` on inverse lookup or a decoding error on a left join.

Only call `allow_unlink` for an authorized editor. The unlink checks the child ID and every original owner field before clearing the nullable fields. A stale reference aborts the save. Even with eight nullable fields the query fits the driver's 16 bindings by writing SQL `NULL` and binding all nine IDs. Run `scripts/showcase nested` to see a moved recording roll back a rename and an earlier title edit.

## Removing children explicitly

Both operations are disabled by default. Choose permissions in application code for the authorized collection. A removal row must contain exactly the child identity field and the reserved `_remove` field. It bypasses both the ordinary field validator and the assignment callback. Never use the callback as your authorization check.

| Request | Required permission | Result |
| --- | --- | --- |
| `id=6` and `_remove=unlink` | `allow_unlink()` on a nullable relationship | Clear the foreign key and retain the track. |
| `id=7` and `_remove=delete` | `allow_delete()` | Delete the track itself. |
| No row for an existing track | None | Retain the track and its link, even with both permissions enabled. |

This example opts into both operations for an editor. Use only `allow_unlink()` when the caller can detach tracks but cannot delete them. The model, association and database column must all permit a missing owner for unlinking.

```rust
pub fn curate(
    current: &pack_db::WithChildren<playlists::Playlist, playlists::Track>,
    name: &str,
    rows: &[Vec<(&str, &str)>],
) -> Result<playlists::Edit, Vec<pack_db::NestedError>> {
    use pack_db::{cast, PageLimit};
    use playlists::{Playlist, Track};

    let scope = Playlist::tracks().unwrap()
        .nested(Track::id().unwrap(), PageLimit::new(8).unwrap()).unwrap()
        .allow_unlink()
        .allow_delete();
    let parent = cast!(Playlist { name }, &[("name", name)] => name);
    scope.cast(Some(current), parent, rows, |row| cast!(Track { title }, row => title))
}
```

Pass a successful changeset to `playlists::save` above. All operations share the same input limit and run in order. Each supplied ID must occur exactly once in the input and belong to the preloaded scope. A removal with repeated controls, an unknown action, a missing ID or extra fields invalidates the submission. A removal checks the owner and child ID again in SQL. A missing or moved track aborts the save, including any earlier removals. The error index always refers to the original input.

**Preview API change.** `changes.children()` now returns a slice of `ChildChange` values. Match `Insert(value)`, `Update(id, value)`, `Unlink(id)` or `Delete(id)`. Replace tuple access `change.0` with `change.id()`. A removal has no fields to assign. Only inserts and updates appear in the saved collection. The `HasMany::delete_by_key` receiver now borrows the association. Existing method calls work unchanged.

## Nested preloads

Start with an ordered page of records. Use the same method for [one-to-one and inverse links](#loading-a-borrower-and-card). For a collection, pass a declared `has_many` and a child selection to `preload`. Give the child selection its own filters, ordering and limit. To read another level, call `preload` on that selection too. In this example the results contain members, their borrowed books and the reading-list entries for a particular reader.

```rust
pub mod requests {
    use pack_db::{associations, model, FetchError, Id, Order, PageLimit, Session, WithChildren};

    model! { pub struct Member("members") { pub id: Id } }
    model! {
        pub struct Book("books") {
            pub id: Id,
            pub holder: Option<Id> => "holder_id",
        }
    }
    model! { pub struct Reading("reading_list") { pub member_id: Id, pub book_id: Id, pub pinned: bool } }
    associations! {
        pub has_many Member::books(id) => Book::borrower(holder?);
        pub has_many Member::readings(id) => Reading::member(member_id);
        pub has_many Book::readings(id) => Reading::book(book_id);
    }

    pub type Loans = WithChildren<Member, WithChildren<Book, Reading>>;

    pub fn requests<S: Session>(tx: &mut S, reader: Id) -> Result<Vec<Loans>, FetchError<S::Error>> {
        let page = PageLimit::new(10).unwrap();
        let mut members = Member::select(page)?;
        members.order_by(&Member::id()?, Order::Asc)?;
        let mut books = Book::select(page)?;
        books.order_by(&Book::id()?, Order::Asc)?;
        let mut wanted = Reading::select(page)?;
        wanted.eq(&Reading::member_id()?, &reader)?
            .order_by(&Reading::book_id()?, Order::Asc)?;
        let loans = books.preload(Book::readings()?, wanted);
        tx.all(members.preload(Member::books()?, loans))
    }
}
```

Each has-many node has a `record` and a `children` vector. A book with no matching request stays in its member's collection with an empty vector. Iterating over the result performs no I/O. Run `scripts/showcase lending` for a [complete example](../crates/db/examples/lending.rs) that reads an uncommitted change and checks its rollback.

| Result | SQL statements |
| --- | --- |
| No members | 1 |
| Members with no matching books | 2 |
| Members with books, even when no requests match | 3 |

- Each has-many query shares one limit across the entire parent page. With a ten-book limit, one member can occupy all ten slots. An empty collection describes this page only. Use [per-parent limits](#per-parent-limits) when each parent needs its own page.
- Each `has_one` or `has_many` step needs a distinct parent key for every record on that level. Duplicate parent keys or a row with a missing or unrelated foreign key fail the read.
- PostgreSQL binds all the parent IDs in one `bigint[]` or `uuid[]` parameter, leaving 14 parameters for that child query's filters. Each query can return up to 64 rows. Put access checks on the root and any independently restricted child selection.
- `db.all` can see a new snapshot for each statement. For a consistent graph use `tx.all` inside [Repeatable Read](#transaction-isolation). A failed association returns `FetchError::Preload` with the depth (first child is 1) and cause. No partially loaded result escapes.
- Use a [join](#association-joins) for pairs in one statement. Use a preload to preserve the parent page while loading grouped children. Use `children_many` to attach one shared child page to parent records already in memory.

### Loading a borrower and card

Call `preload` with either end of a declared association. Here a book may have no borrower, and a borrower may have no card. Following these links takes at most three SELECTs for the entire shelf. A shelf of available books needs only the first query.

```rust
pub mod shelf {
    use pack_db::{associations, model, FetchError, Id, Order, PageLimit, Session, WithChild, WithParent};
    use std::sync::Arc;

    model! { pub struct Member("members") { pub id: Id } }
    model! { pub struct Card("cards") { pub member: Id => "member_id", pub number: Id, pub active: bool } }
    model! { pub struct Book("books") { pub id: Id, pub holder: Option<Id> => "holder_id" } }
    associations! {
        pub has_many Member::books(id) => Book::borrower(holder?);
        pub has_one Member::card(id) => Card::owner(member);
    }

    pub type Loan = WithParent<Book, Option<Arc<WithChild<Member, Card>>>>;

    pub fn shelf<S: Session>(tx: &mut S) -> Result<Vec<Loan>, FetchError<S::Error>> {
        let page = PageLimit::new(64).unwrap();
        let mut books = Book::select(page)?;
        books.order_by(&Book::id()?, Order::Asc)?;
        let readers = Member::select(page)?.preload(Member::card()?, Card::select(page)?);
        tx.all(books.preload(Book::borrower()?, readers))
    }
}
```

| Association | Field on the result | Missing match |
| --- | --- | --- |
| `Member::books()` | `children: Vec<Book>` | Empty vector |
| `Member::card()` | `child: Option<Card>` | `None` |
| `Card::owner()` | `parent: Arc<Member>` | `MissingParent` error |
| `Book::borrower()` | `parent: Option<Arc<Member>>` | `None` for a NULL key, otherwise `MissingParent` |

The table shows a single hop. With nesting, a related record carries the next relationship too. In the example, `loan.parent.as_ref()` gives the borrower if present, and `borrower.child.as_ref()` gives their card. Books with the same borrower share one loaded object and its card through `Arc`. Sharing applies within that level of one query.

- The root page controls how many books you get. For a single related record, the loader derives its own cap from the number of distinct keys, replacing the related selection's limit. A filter can hide a card and yield `None`. Filtering out a referenced borrower fails the lookup because the book has a non-null key.
- Enforce a unique foreign key for `has_one`. With fewer than 64 keys, the loader requests an extra row to catch duplicate matches. At 64 keys, PostgreSQL sorts larger groups first so a duplicate cannot hide beyond the result cap. The output retains root order. Ambiguous results fail before any deeper lookup.
- If you already have records in memory, use the [standalone relationship methods](#one-to-one-and-optional-relationships). Single-column links use individual bindings for up to 15 distinct keys. [Composite links](#reading-composite-associations) use two arrays.

### Reusing a loaded parent

Use `with_inverse()` when a child needs to travel with the owner you just loaded. For example, a flat reading list can keep a link from each volume to its shelf. The [library models](#named-and-composite-keys) identify each shelf by both library and shelf number.

```rust
pub type LocatedVolume = pack_db::WithParent<library::Volume, std::sync::Arc<library::Shelf>>;

pub fn reading_list<D: pack_db::Database>(db: &D, library_id: pack_db::Id)
    -> Result<Vec<LocatedVolume>, pack_db::FetchError<D::Error>>
{
    use library::{Shelf, Volume};
    use pack_db::{Order, PageLimit};

    let mut shelves = Shelf::select(PageLimit::new(10).unwrap())?;
    shelves.eq(&Shelf::library()?, &library_id)?
        .order_by(&Shelf::number()?, Order::Asc)?;
    let volumes = Volume::select(PageLimit::new(2).unwrap())?;
    let query = shelves
        .preload_per_parent(Shelf::volumes()?, volumes, Volume::number()?, Order::Desc)?
        .with_inverse();
    Ok(db.all(query)?.into_iter().flat_map(|row| row.children).collect())
}
```

A populated shelf page takes two SELECTs. Each item exposes `item.record.title` and `item.parent.number`. Volumes from one shelf share its `Arc` even after the group is dropped. To keep empty shelves, return the grouped results from `db.all(query)` before flattening. An empty root page takes one SELECT.

- Call `with_inverse()` after the last `has_many` or `has_one` at a level. All such siblings share the same owner. Even a nullable key has a definite owner for every matched child.
- Opt in separately at each nested level. The link points to the immediate model, which holds no back-reference to the result tree. Separate calls to the database load separate records.
- To filter or reload the parent, use an explicit `belongs_to` preload. It still issues its own query. A level that includes a `belongs_to` branch cannot use `with_inverse()`.

### Loading sibling associations

Chain calls on the same query to fetch several relationships for each root record. Build the next selection inside a relationship to go one level deeper. The following example uses the shelf models above to load each member's card and two loans with the highest book IDs.

```rust
pub type Overview = pack_db::WithRelations<shelf::Member, (Option<shelf::Card>, Vec<shelf::Book>)>;

pub fn overview<S: pack_db::Session>(tx: &mut S)
    -> Result<Vec<Overview>, pack_db::FetchError<S::Error>>
{
    use pack_db::{Order, PageLimit};
    use shelf::{Book, Card, Member};

    let page = PageLimit::new(20).unwrap();
    let mut members = Member::select(page)?;
    members.order_by(&Member::id()?, Order::Asc)?;
    let loans = Book::select(PageLimit::new(2).unwrap())?;
    let query = members
        .preload(Member::card()?, Card::select(page)?)
        .preload_per_parent(Member::books()?, loans, Book::id()?, Order::Desc)?;
    tx.all(query)
}
```

Read `row.record` for the member and destructure the results with `let (card, loans) = row.related;`. The order follows the calls. A third call pairs the previous result with its own, as in `let ((card, loans), requests) = row.related;`.

- A populated page takes three SELECTs in this example. The members are read once, followed by cards and then books. An empty member page takes one SELECT. A member without a card keeps their loans.
- Each branch gets its own filters, parameters and result limit. The example reserves up to forty books for twenty members. See [per-parent limits](#per-parent-limits) for the budget calculation.
- Each branch runs through its descendants before the next sibling begins. To keep a consistent view across queries, use a [Repeatable Read transaction](#transaction-isolation). A failure stops later queries and discards partial results. `FetchError::PreloadBranch` reports the one-based depth, zero-based sibling index and underlying error.

### Per-parent limits

To load up to **two books per member**, pass the association and child selection to `preload_per_parent`. The last two arguments specify the child key and direction that break ties. This example takes the two highest book IDs per member, then the lowest reader ID for each selected book. It uses the declarations above.

```rust
pub fn member_picks<S: pack_db::Session>(tx: &mut S)
    -> Result<Vec<requests::Loans>, pack_db::FetchError<S::Error>>
{
    use pack_db::{Order, PageLimit};
    use requests::{Book, Member, Reading};

    let mut members = Member::select(PageLimit::new(10).unwrap())?;
    members.order_by(&Member::id()?, Order::Asc)?;
    let books = Book::select(PageLimit::new(2).unwrap())?;
    let requests = Reading::select(PageLimit::new(1).unwrap())?;

    let loans = books.preload_per_parent(
        Book::readings()?, requests, Reading::member_id()?, Order::Asc,
    )?;
    tx.all(members.preload_per_parent(
        Member::books()?, loans, Book::id()?, Order::Desc,
    )?)
}
```

With ten members, this returns at most twenty books and twenty reading-list entries in at most three SELECTs. Members with no matches still have an empty vector. Use `preload` and `preload_per_parent` together when only one level needs its own quota.

- Apply child filters and any leading `order_by` terms before calling `preload_per_parent`. PostgreSQL ranks matching rows within each parent using [ROW_NUMBER](https://www.postgresql.org/docs/16/tutorial-window.html). The [Lending example](../crates/db/examples/lending.rs) sorts by version, then by ID to settle ties.
- Choose a non-null `Id` or `Uuid` unique within the parent. The builder rejects a nullable key, any owner column or a duplicate ordering of that final key with `BuildError::PreloadOrder`. The database schema must enforce uniqueness. The final key counts toward the eight ordering terms.
- The actual parent count times the child limit must fit in 64 rows for each relationship. For a limit of two, 32 parents fit. A 33rd causes `PreloadError::TooManyParents { max: 32 }` before the child SELECT, even if some parents have no matches. Reduce the parent page or the per-parent limit. PostgreSQL may examine more rows than it returns.
- This query requires PostgreSQL. The adapter checks the total result and each group's length. A group over its limit returns `PreloadError::ChildLimitExceeded` with the zero-based parent position. As with shared preloads, child failures carry their depth in `FetchError::Preload`.

## Association filters

Use `exists()` for a source row with at least one related record, `missing()` for a source row with none and `exists_where(condition)` to require a matching record. Each returns a typed predicate. A single PostgreSQL [EXISTS](https://www.postgresql.org/docs/16/functions-subquery.html#FUNCTIONS-SUBQUERY-EXISTS) test answers the question without loading children or duplicating a parent. A member with twelve matching books takes one slot on the page.

The following examples use the [loan models](#association-joins). The first pages through members holding a book with a given title. The second finds books without a borrower, including a NULL holder. The third follows a book to its borrower and then to the borrower's books.

```rust
pub mod loan_filters {
    use super::loans::{Book, Member};
    use pack_db::{BuildError, Id, Order, PageLimit, Select, Text};

    pub fn readers(title: &Text, after: Option<Id>) -> Result<Select<Member>, BuildError> {
        let mut query = Member::select(PageLimit::new(10).unwrap())?
            .page_by(Member::id()?, Order::Asc, after)?;
        query.filter(Member::books()?.exists_where(Book::title()?.eq(title))?)?;
        Ok(query)
    }

    pub fn available() -> Result<Select<Book>, BuildError> {
        let mut query = Book::select(PageLimit::new(10).unwrap())?;
        query.filter(Book::borrower()?.missing()?)?;
        query.order_by(&Book::id()?, Order::Asc)?;
        Ok(query)
    }

    pub fn same_borrowers(title: &Text) -> Result<Select<Book>, BuildError> {
        let mut query = Book::select(PageLimit::new(10).unwrap())?;
        let holds_title = Member::books()?.exists_where(Book::title()?.eq(title))?;
        query.filter(Book::borrower()?.exists_where(holds_title)?)?;
        query.order_by(&Book::id()?, Order::Asc)?;
        Ok(query)
    }
}
```

Pass the selection to `db.all`, `db.pluck` or `db.count_all`. Use `db.exists(query)` when you only need a single yes or no for the whole selection. For a list of members **without a matching title**, negate the complete predicate with `Member::books()?.exists_where(Book::title()?.eq(title))?.negate()`. Negating just the title asks whether some book has a different title. Members with no books satisfy only the first question.

Combine child conditions inside one `exists_where` to require the same child to satisfy both. Two separate existence tests may match two different children. Nested conditions refer to the immediately enclosing record. Each direct relationship uses one of the 64 filter terms. A [through relationship](#many-to-many-reads) requires both a link and a visible target, using two terms. All levels share the 15 filter bindings, plus the outer limit. The PostgreSQL adapter's 8192-byte statement limit still applies. Keep nested conditions shallow and index the foreign keys used to match related records.

Run `scripts/showcase notes` to see [notes with edits or missing revisions](../examples/notes/README.md). Run `scripts/showcase dispatch` for [projects with focus tickets or past completions](../examples/dispatch/README.md).

## Correlated subqueries

To find the highest volume number on each populated shelf, keep a volume only if no higher number exists on that shelf. The [library models](#named-and-composite-keys) use the same table on both sides. `number.gt_outer(number)` compares the candidate inside the subquery with the current volume outside it.

```rust
pub fn highest_numbers<D: pack_db::Database>(db: &D, library_id: pack_db::Id)
    -> Result<Vec<(pack_db::Id, pack_db::Id)>, pack_db::FetchError<D::Error>>
{
    use library::Volume;
    use pack_db::{Order, PageLimit};

    let library = Volume::library()?;
    let shelf = Volume::shelf()?;
    let number = Volume::number()?;
    let higher = library.eq_outer(library)
        .and(shelf.eq_outer(shelf))?
        .and(number.gt_outer(number))?
        .exists()?;

    let mut volumes = Volume::select(PageLimit::new(20).unwrap())?;
    volumes.eq(&library, &library_id)?
        .filter(higher.negate())?
        .order_by(&shelf, Order::Asc)?;
    db.pluck(volumes, (shelf, number))
}
```

The result contains up to twenty pairs of shelf and volume numbers. Pass an authorized library ID and include the library in the comparison too. Without that comparison, a higher number in another library could hide a local result.

- Write `inner.eq_outer(outer)`, `inner.gt_outer(outer)` or `inner.lt_outer(outer)`. Both columns must have the same Rust value type. Comparisons with NULL produce SQL unknown. Use an explicit null test when missing values should match.
- Combine comparisons and ordinary inner predicates with `and` or `or`. Each comparison and each `exists()` costs one filter term. Only bound values use parameter slots. All conditions share the [filter limits](#association-filters).
- Call `exists()` to obtain a predicate on the immediately enclosing model. Negate it to require no match. Negating a condition *before* calling `exists()` asks for a row satisfying the opposite condition.
- The [shortlist example](../crates/db/examples/migrations.rs) applies eligibility to both the candidate and its competitors, then breaks a priority tie by volume number. Run `scripts/showcase migrations` to compare it with PostgreSQL `DISTINCT ON`.

### Comparing against a selected column

Use `in_query` to compare a value with a page of results. The [request models](#nested-preloads) record a book's current borrower and each reader's pinned titles. This query finds loans among the two lowest numbered pinned titles **for that borrower**.

```rust
pub fn pinned_loans<D: pack_db::Database>(db: &D)
    -> Result<Vec<pack_db::Id>, pack_db::FetchError<D::Error>>
{
    use pack_db::{Order, PageLimit};
    use requests::{Book, Reading};

    let mut pins = Reading::select(PageLimit::new(2).unwrap())?;
    pins.eq(&Reading::pinned()?, &true)?
        .order_by(&Reading::book_id()?, Order::Asc)?;
    let borrower = Reading::member_id()?.eq_outer(Book::holder()?);
    let selected = Book::id()?.in_query(pins.correlate(borrower)?, Reading::book_id()?)?;

    let mut books = Book::select(PageLimit::new(20).unwrap())?;
    books.filter(selected)?.order_by(&Book::id()?, Order::Asc)?;
    db.pluck(books, Book::id()?)
}
```

Pass a plain selection when every outer row should see the same page. Use `correlate` to apply an outer comparison before the inner ordering and limit. The projected column must belong to the inner model and have the same value type as the outer column. Each inner limit uses one binding.

For the single lowest numbered pin, change the inner limit to one and use `eq_query`. Scalar comparisons (`eq_query`, `lt_query`, `gt_query`) return `BuildError::ScalarLimit` for larger pages. Choose a deterministic ordering when more than one candidate could match.

An empty scalar subquery yields NULL. An empty membership query yields false. When no value matches and the projected page contains NULL, membership is unknown and stays unknown under negation. Use [NOT EXISTS](#correlated-subqueries) for absence checks when the projected column can be NULL. The [inventory example](../crates/db/examples/bulk.rs) exercises these cases with two depots in `scripts/showcase bulk`.

## Combining query results

Use a [PostgreSQL set operation](https://www.postgresql.org/docs/16/queries-union.html) when two queries return the same kind of value. Here a reader's loans and pinned books can overlap. Select up to five book IDs from each list, then keep the three lowest distinct IDs across those pages. Both branches use the [request models](#nested-preloads) and the same reader.

```rust
pub fn reader_picks<D: pack_db::Database>(db: &D, reader: pack_db::Id)
    -> Result<Vec<pack_db::Id>, pack_db::FetchError<D::Error>>
{
    use pack_db::{Order, PageLimit};
    use requests::{Book, Reading};

    let five = PageLimit::new(5).unwrap();
    let mut loans = Book::select(five)?;
    loans.eq(&Book::holder()?, &reader)?
        .order_by(&Book::id()?, Order::Asc)?;
    let mut pins = Reading::select(five)?;
    pins.eq(&Reading::member_id()?, &reader)?
        .eq(&Reading::pinned()?, &true)?
        .order_by(&Reading::book_id()?, Order::Asc)?;

    let borrowed = loans.project(Book::id()?)?;
    let saved = pins.project(Reading::book_id()?)?;
    let mut picks = borrowed.union(saved, PageLimit::new(3).unwrap())?;
    picks.order_by(&Book::id()?, Order::Asc)?;
    db.all(picks)
}
```

Each method takes the other projected query and a result limit. All branches run in one statement through `db.all` or `tx.all`. The order of method calls controls grouping, so `a.union(b, page)?.intersect(c, page)?` intersects the combined page with `c`.

| Operation | Distinct rows | Keeping duplicates |
| --- | --- | --- |
| Either page | `union` | `union_all` adds occurrences |
| Both pages | `intersect` | `intersect_all` takes the smaller count |
| Left page minus right | `except` | `except_all` subtracts occurrences down to zero |

- Match the Rust types and order of projected fields, including `optional()` for nullable columns. A tuple matches as a whole. Check the meaning of same-type fields yourself. Each field name can appear once per projection.
- Order each input before projecting to choose which rows reach the operation. Combined results have their own order. Use projected columns from the leftmost input and include a tie breaker when paging. A limit on either input can exclude matches.
- A union accepts a row if one complete projection can decode it. An intersection checks both projections. A difference checks the left one. PostgreSQL returns no source tag.
- The statement shares 64 filter terms and 16 parameter slots. Each input and each combination uses one slot for its limit. The adapter's 8192-byte statement limit still applies.

Run `scripts/showcase lending` for [a comparison of all six operations](../crates/db/examples/lending.rs). One book is on loan and two readers request the only available copy of another. Subtracting available books with `except` identifies the one unavailable title. Using `except_all` leaves two unfilled requests.

## Common table expressions

Use a [PostgreSQL common table expression](https://www.postgresql.org/docs/16/queries-with.html) to reuse a page in one statement. For example, find the cheapest and most expensive offers among a supplier's five newest active prices. The [price model](#projections-and-aggregates) uses increasing IDs for arrival order. Apply the supplier and archive filters before taking five rows so that other offers cannot crowd out eligible prices.

```rust
pub fn price_bounds<D: pack_db::Database>(db: &D, supplier: pack_db::Id)
    -> Result<Vec<(pack_db::Id, i64)>, pack_db::FetchError<D::Error>>
{
    use pack_db::{Order, PageLimit};
    use report::Price;

    let id = Price::id()?;
    let cents = Price::cents()?;
    let mut active = Price::select(PageLimit::new(5).unwrap())?;
    active.eq(&Price::supplier()?, &supplier)?
        .is_null(&Price::retired()?)?
        .order_by(&id, Order::Desc)?;
    let recent = active.project((id, cents))?.cte("recent_prices")?;

    let one = PageLimit::new(1).unwrap();
    let mut low = recent.project((id, cents), one)?;
    low.order_by(&cents, Order::Asc)?.order_by(&id, Order::Asc)?;
    let mut high = recent.project((id, cents), one)?;
    high.order_by(&cents, Order::Desc)?.order_by(&id, Order::Asc)?;

    let mut bounds = low.union(high, PageLimit::new(2).unwrap())?;
    bounds.order_by(&cents, Order::Asc)?.order_by(&id, Order::Asc)?;
    db.all(bounds)
}
```

Both branches break ties by lowest ID. When they pick the same offer, `union` returns it once. Use `union_all` to keep both occurrences. The outer order controls how the caller sees the results.

- Reuse the same handle to emit one definition and bind its parameters once. Give a dependent page its own name with `.cte("...")`. Independent definitions with the same name return `BuildError::DuplicateCte`.
- Each reference can select and filter only fields exported by the definition. For example, `low.filter(cents.lt(&100))?` restricts the low branch to offers below a dollar **within** the five most recent prices. Order by fields selected on that branch.
- A named set operation takes its column names and model from the leftmost input. When reading it, the new projection's field validators apply to all returned rows. Choose compatible field constraints across inputs.
- Definitions are read-only and nonrecursive. PostgreSQL decides whether to inline or materialize them. Each distinct definition, reference and combination has its own limit. The entire statement shares the [set operation budgets](#combining-query-results).

Run `scripts/showcase bulk` for an [inventory example](../crates/db/examples/bulk.rs) that selects two aisle groups from a single page of four arrivals in one database read.

## Recursive associations

Use `recursive` to follow a self association in one PostgreSQL statement. For example, two libraries can each have a section numbered 1. Declare both parts of the link so every step stays in the starting library. Enforce a unique key on `(library_id, number)` and a foreign key from `(library_id, parent_number)` to that pair.

```rust
pub mod directory {
    use pack_db::{associations, model, BuildError, Id, Order, PageLimit, Recursive, Text};

    model! {
        pub struct Section("sections") {
            pub library: Id => "library_id",
            pub number: Id,
            pub parent: Option<Id> => "parent_number",
            pub title: Text(32),
            pub published: bool,
        }
    }

    associations! {
        pub has_many Section::children(library, number) => Section::owner(library, parent?);
    }

    pub fn subtree(library: Id, number: Id, depth: u8)
        -> Result<Recursive<Section>, BuildError>
    {
        let mut visible = Section::select(PageLimit::new(16).unwrap())?;
        visible.eq(&Section::published()?, &true)?
            .order_by(&Section::title()?, Order::Asc)?;
        visible.recursive(Section::children()?, (library, number), depth)
    }
}
```

Pass the authorized library ID to `db.all(directory::subtree(library, number, 2)?)`. Each `AtDepth` contains a `record` and a `depth`. The root is at zero, children at one and grandchildren at two. An absent or unpublished root gives an empty page. An unpublished child blocks the entire path through it.

- Use `Section::owner()?` in place of `Section::children()?` to walk toward the root. Both directions start at the supplied section. For single-column links pass just the owner's `Id` or `Uuid`.
- To read only titles, pass `subtree(library, number, 2)?.select(Section::title()?)?` to `db.all` or `tx.all`. Relationship and ordering columns stay inside the query. Depth takes one of the 64 result columns.
- PostgreSQL 14 or newer uses [CYCLE](https://www.postgresql.org/docs/16/queries-with.html#QUERIES-WITH-CYCLE) to stop at a repeated identity on a path. The repeated visit is omitted. Results come in depth order, then the requested ordering within each level, with missing identity columns added as tie-breakers. All these terms share the eight-column ordering budget.
- Maximum depth counts edges and accepts 0 through 63. The page limit covers all levels together. A result can end partway through a level. The query stops expanding at the smaller of the requested depth and the page size minus one. A broad level can still require a large sort. Index the foreign key and choose a depth appropriate to the data.
- The root and maximum depth use two of the 15 filter bindings, or three for a composite root. Scope filters bind once. Put visibility rules on the source before calling `recursive`.

Run `scripts/showcase lending` for a [cyclic catalog](../crates/db/examples/lending.rs) with an unpublished branch and projected ancestor reads.

## Association joins

Use a join to read pairs of records in one SQL statement. Both `db.all` and `tx.all` accept the resulting query. Start with a selection on the left model and follow a declared relationship. You can [keep joining](#joining-multiple-associations) from either end.

| Method | Row type | When a row has no match |
| --- | --- | --- |
| `inner_join` | `(Book, Member)` | Skip the unborrowed book |
| `left_join` | `(Member, Option<Book>)` | Return the member once with `None` |

```rust
pub mod loans {
    use pack_db::{associations, model, BuildError, Database, Id, Order, PageLimit, Postgres, Text};

    model! { pub struct Member("members") { pub id: Id, pub name: Text(32) } }
    model! {
        pub struct Book("books") {
            pub id: Id,
            pub title: Text(64),
            pub holder: Option<Id> => "holder_id",
        }
    }
    associations! { pub has_many Member::books(id) => Book::borrower(holder?); }

    pub fn sample(db: &Postgres<'_>, member: Id, title: &Text) -> Result<(), BuildError> {
        let page = PageLimit::new(10).unwrap();
        let mut reader = Member::select(page)?;
        reader.eq(&Member::id()?, &member)?;
        let mut loans = reader.left_join(Member::books()?)?;
        loans.on(Book::title()?.eq(title))?.order_by(&Book::id()?, Order::Asc)?;
        let matches: Vec<(Member, Option<Book>)> = db.all(loans).unwrap();

        let mut shelf = Book::select(page)?;
        shelf.order_by(&Book::id()?, Order::Asc)?;
        let borrowed: Vec<(Book, Member)> = db.all(shelf.inner_join(Book::borrower()?)?).unwrap();
        assert!(matches.len() <= 10 && borrowed.len() <= 10);
        Ok(())
    }
}
```

The left filter selects the member in WHERE. The right predicate in `on` restricts which books match. A member without that title still appears. A missing member produces an empty vector. [Notes](../examples/notes/src/model.rs) uses that distinction for revision history. [Dispatch](../examples/dispatch/src/store.rs) uses an inner join for the required project on each ticket.

A page counts **joined rows**. To filter the source without returning pairs, use [association filters](#association-filters). A member with three matching books takes three slots and can span the page boundary. To page members with a separate limit per collection, use [join_per_parent](#paging-children-per-parent). To keep one copy of each borrower, use `parents`. Enforce a `has_one` key with a unique constraint. A join returns every match.

By default the query returns both complete models. Fixed aliases distinguish repeated column names and self joins. Order the left side before joining and append right-side ordering on the join. Both sides share 64 columns, 64 predicate terms, 15 filter parameters plus the limit, and eight orderings. Run `scripts/showcase lending` for [the complete program](../crates/db/examples/lending.rs).

### Paging children per parent

To show ten members with their two newest book IDs **in one PostgreSQL statement**, page the members before expanding the collection. `join_per_parent` uses a [lateral join](https://www.postgresql.org/docs/16/queries-table-expressions.html#QUERIES-LATERAL). A prolific reader gets two slots. A member without books still appears with an empty `children` vector.

```rust
pub mod recent_loans {
    use super::loans::{Book, Member};
    use pack_db::{BuildError, Id, Order, PageLimit, ReadQuery, WithChildren};

    pub fn page(after_member: Option<Id>, resume: Option<(Id, Id)>)
        -> Result<impl ReadQuery<Output = WithChildren<Id, Id>>, BuildError>
    {
        let members = Member::select(PageLimit::new(10).unwrap())?
            .page_by(Member::id()?, Order::Asc, after_member)?;
        let books = Book::select(PageLimit::new(2).unwrap())?;
        let mut query = members.join_per_parent(
            Member::books()?, books, Book::id()?, Order::Desc,
        )?;
        if let Some((member_id, last_book_id)) = resume {
            query.after(member_id, last_book_id)?;
        }
        query.select(Member::id()?, Book::id()?)
    }
}
```

Start with `db.all(recent_loans::page(None, None)?)?`. If member 1 has IDs 14, 12 and 1, the first page shows 14 and 12. Pass `Some((member_id, last_book_id))` with 1 and 12 to show only 1 for that member. Everyone else starts at their newest book again. To move to the next set of members, pass the last member ID as `after_member`. The parent query determines membership even if you supply a checkpoint for someone outside the page.

- Apply filters to the child selection before joining. Give the complete child order to `join_per_parent`. Use a stable key unique within the parent. [Nullable and text tuples](#nullable-and-text-cursors) work here too. For ties, use a tuple such as `(version, id)`, matching directions and the full tuple in `after`. Call `after` once per member you want to resume. Keep the previous positions for any other members you want to stay on later pages. Concurrent changes can affect later reads.
- Omit `select` for full records. Projected reads include any missing relationship and ordering columns for validation. The query preserves your parent ordering and appends missing parent key columns in ascending order. Keep foreign key columns out of the child order because they are constant within a group. A malformed group or a cursor that fails to advance returns `FetchError::InvalidCursor`.
- Parent limit × child limit must fit in 64 rows. Allow up to 64 result columns, 64 filter terms, eight ordering fields per side and 14 bindings across filters and checkpoints. Both limits also use bindings. Each checkpoint costs up to two bindings per child ordering field, plus one extra binding for each owner field after the first. For example, with no filters you can resume seven members or four [composite shelves](#resuming-one-shelf) on a single child ID. A two-field child cursor allows three members or two shelves. An eight-field child cursor fits the first page only. For deeper relationships or larger parent pages, consider [per-parent preloads](#per-parent-limits).

Run `scripts/showcase lending` to [compare both approaches](../crates/db/examples/lending.rs) across a tie. [Notes](../examples/notes/README.md) pages revisions newest first. [Dispatch](../examples/dispatch/README.md) filters tickets before taking two per project.

### Selecting joined fields

Call `select(left, right)` after filtering and ordering. Each argument can be one column or a tuple from that side of the relationship. These queries use the [loan models](#association-joins) above.

```rust
pub mod loan_pairs {
    use super::loans::{Book, Member};
    use pack_db::{BuildError, Id, Order, PageLimit, ReadQuery, Text};

    pub fn titles(member: Id, page: PageLimit)
        -> Result<impl ReadQuery<Output = (Text, Option<Text>)>, BuildError>
    {
        let mut reader = Member::select(page)?;
        reader.eq(&Member::id()?, &member)?;
        let mut loans = reader.left_join(Member::books()?)?;
        loans.order_by(&Book::id()?, Order::Asc)?;
        loans.select(Member::name()?, Book::title()?)
    }

    pub fn borrowed(page: PageLimit)
        -> Result<impl ReadQuery<Output = ((Id, Text), Text)>, BuildError>
    {
        let mut books = Book::select(page)?;
        books.order_by(&Book::id()?, Order::Asc)?;
        books.inner_join(Book::borrower()?)?
            .select((Book::id()?, Book::title()?), Member::name()?)
    }
}
```

Run `db.all(loan_pairs::titles(member, page)?)?` to get one pair per book. A member with no books yields one pair with `None`. An unknown member yields no pairs. Use `tx.all(loan_pairs::borrowed(page)?)?` inside a transaction to read only books that have a borrower.

A left join wraps the whole right selection in `Option`. For a nullable column, add `.optional()` just as for `pluck`. A matched row with a single NULL field yields `Some(None)`. A missing row yields `None`.

The query reads each relationship key once to verify the pair, even if you omit both keys from the result. The 64-column limit includes these internal fields. A narrow selection can fit even when the two complete models exceed that limit. The builder checks projected width at `select` and full-record width at `all`, before sending SQL. A repeated column on the same side is rejected.

[Notes](../examples/notes/src/model.rs) reads revisions without loading the current note body. [Dispatch](../examples/dispatch/src/store.rs) uses `on` for its activity cursor so an exhausted page still identifies the ticket.

### Joining multiple associations

Follow another association with `inner_join` or `left_join`. Each step starts from the last model. To add a second association of the original model, use `inner_join_from_source` or `left_join_from_source`.

This query uses the [shelf models](#mixing-uuid-and-integer-keys) to list featured placements with their books. It follows a UUID key and then an integer key in one statement.

```rust
pub mod featured_books {
    use super::shelves::{Book, Placement, Shelf};
    use pack_db::{BuildError, Id, Order, PageLimit, ReadQuery, Uuid};

    pub fn list(page: PageLimit)
        -> Result<impl ReadQuery<Output = ((Uuid, Option<bool>), Option<Id>)>, BuildError>
    {
        let mut shelves = Shelf::select(page)?;
        shelves.order_by(&Shelf::id()?, Order::Asc)?;
        let mut placements = shelves.left_join(Shelf::placements()?)?;
        placements.on(Placement::featured()?.eq(&true))?
            .order_by(&Placement::book_id()?, Order::Asc)?;
        let books = placements.left_join(Placement::book()?)?;
        books.select((Shelf::id()?, Placement::featured()?), Book::id()?)
    }
}
```

Use `db.all(featured_books::list(page)?)?` or `tx.all`. Each join adds a pair around the result so far. Without `select`, these two left joins produce `((Shelf, Option<Placement>), Option<Book>)`. With the selection above, a shelf without a featured placement gives `((shelf_id, None), None)`. Changing the last join to an inner join removes that row.

| Starting point | Example | Result |
| --- | --- | --- |
| Latest model | [Dispatch event](../examples/dispatch/src/store.rs) | Activity to ticket to project. The requested project must own the ticket. |
| Original model | [Notes comparison](../examples/notes/src/model.rs) | Note to two independent revisions. Either side may be missing. |

Add `on` and `order_by` to the step that owns the column before adding the next join. Predicates in ON bind in path order, followed by source filters and the limit. Repeated tables receive independent aliases. The entire query shares the column, predicate, binding and ordering limits above. Each binding includes any missing relationship keys once for validation.

Two independent collections with three and four matches produce twelve rows per source. Constrain each match, as Notes does with unique versions, or use [sibling preloads](#loading-sibling-associations) for separate lists. The page limit counts result rows. Grouped reports currently support one join.

### Grouping joined rows

To calculate one result per member, group by the member ID. This [loan report](#association-joins) ranks members by how many copies of one title they hold. Pass `minimum = 0` to include members who hold none.

```rust
pub mod loan_report {
    use super::loans::{Book, Member};
    use pack_db::{Database, FetchError, GroupedRows, Id, Order, PageLimit, Text};

    pub fn by_title<D: Database>(
        db: &D, title: &Text, minimum: u64, page: PageLimit,
    ) -> Result<GroupedRows<Id, (u64, Option<Id>)>, FetchError<D::Error>> {
        let mut loans = Member::select(page)?.left_join(Member::books()?)?;
        loans.on(Book::title()?.eq(title))?;
        let mut groups = loans.group_by(Member::id()?)?;
        groups.having(Book::id()?.count().gte(&minimum))?
            .order_by(Book::id()?.count(), Order::Desc)?;
        db.grouped(groups, (Book::id()?.count(), Book::id()?.min()))
    }
}
```

For two copies with IDs 5 and 9, the measures are `(2, Some(5))`. For a member with no matches, they are `(0, None)`. A left join still emits a row for that member, so `count_rows()` would return one. Count a non-null child key when you want the number of matches. Use `inner_join` to omit unmatched members entirely.

- **Keys** come from the left model. Include the ID in a tuple such as `(Member::id()?, Member::name()?)` to keep members with the same name separate. Only the requested fields define a group.
- **Calculations** use the right model. Put match conditions in `on`, filter groups with `having`, and call `db.grouped` or `tx.grouped`. Parameters follow SQL order, starting with ON, then WHERE, HAVING and the limit.
- **Paging** limits groups after calculation. The report above breaks equal counts by ascending member ID. To page by ID, use `page_by` on the source and keep ID as the leading order. A lone ID cursor cannot resume a ranking by count. Ordering by an ungrouped field, including a right-side field before grouping, returns `BuildError::UngroupedOrder`.

Run [Notes](../examples/notes/README.md) for revision totals or type `workload` in [Dispatch](../examples/dispatch/README.md) to find the first focus ticket on every board.

## Bulk writes

Run `scripts/showcase bulk` to follow the [inventory import](../crates/db/examples/bulk.rs). Use the same typed builders as a single write. The method on `Database` or `BulkSession` determines how many rows can change.

```text
let rows = vec![
    Stock::insert()?.set(Stock::sku()?, &first)?.set(Stock::depot()?, &north)?,
    Stock::insert()?.set(Stock::sku()?, &second)?.set(Stock::depot()?, &north)?,
];
let inserted = db.insert_all(rows)?;

let publish = Stock::update(Stock::depot()?, &north)?
    .optimistic_lock(Stock::version()?, expected)?
    .set(Stock::state()?, &ready)?;
let updated = db.update_all(publish)?;

let remove = Stock::delete(Stock::depot()?, &north)?
    .filter(Stock::state()?, &ready)?;
let deleted = db.delete_all(remove)?;
```

Each call opens its own transaction and returns PostgreSQL's affected count as a `u64`. To make several operations atomic, import `BulkSession` and use `tx.insert_all`, `tx.update_all` and `tx.delete_all` inside one `db.transaction` callback. Propagate errors with `?`. Reconcile an uncertain commit before retrying.

- **Insert.** Supply a vector of typed inserts with the same target, column set, conflict policy and constraint declarations. Order can differ between assignments. Skipping a column in every row uses its database default. Explicit NULL occupies a binding. An empty vector returns zero without opening a connection. Use a single insert for `set_from`.
- **Batch size.** The library checks all rows and prepares the statements in memory before opening the transaction. Each statement uses up to 16 bindings of up to 8192 bytes each. Three assigned fields fit five rows per statement. A later rejection rolls back all earlier statements in that call. A constraint violation can still consume a sequence value.
- **Conflicts.** A duplicate normally aborts the batch. Apply `on_conflict_do_nothing` to every insert to skip conflicts on that key. Only rows actually inserted count when skipping. For replacements, see [upserts](#upserts). `BuildError::InconsistentBatch` identifies a zero-based input row. A named database constraint error identifies the field, without attributing it to a particular row.
- **Update and delete.** A required equality and any extra filters scope one statement. Every matching row can change. Include ownership conditions explicitly. A version guard updates only rows at the expected version. Compare the returned count inside a transaction if a partial match should abort the operation.
- **Results.** Counts come from PostgreSQL's command tag. A count can exceed the 64-row read cap. No returned records are fetched or decoded. Use `insert`, `update` or `delete` when the caller needs one returned record and a multi-row result must abort. Use `Insert::batch(rows)?` or `change.bulk_statement()?` to inspect SQL offline. Keep bindings out of logs.

### Returning bulk records

When you need the stored records, pass a `PageLimit` to a returning method. This [inventory example](../crates/db/examples/bulk.rs) also exercises a version check, a skipped conflict and a rollback on a malformed returned row.

```text
let limit = PageLimit::new(10).unwrap();
let stored = db.insert_all_returning(rows, limit)?;
let changed = db.update_all_returning(publish, limit)?;
let removed = db.delete_all_returning(remove, limit)?;
```

Each call returns a vector of models. Its length is the number of returned rows. Inserts include defaults and upsert replacements, updates contain the new values and deletes contain the removed records. A skipped conflict has no entry. Match records by key rather than assuming input order. Preview a batch with `Insert::batch_returning(rows)?`.

The limit of 1–64 applies across all statements in one call. It never truncates the write. If the result fills the limit, later statements can still succeed by skipping every conflict. An excess PostgreSQL row closes the connection, aborts the transaction and surfaces both the row-limit error and the failed explicit rollback. Use count-only methods for larger result sets.

Models decode before commit. `WriteError::DecodeAt { row, error }` identifies the zero-based position in the returned records across all statements. For several operations in one transaction, import `ReturningSession` and propagate each error with `?` from the callback. Each operation has its own limit.

## Upserts

Run `scripts/showcase upserts` to [update a supplier catalog](../crates/db/examples/upserts.rs). A supplier can have several historical prices per SKU and only one current price. Start with the constraint in the migration. Earlier full-index declarations need the new field `predicate: None` to reproduce their original SQL.

```text
Change::Index {
    name: "current_price",
    table: "prices",
    columns: &["supplier_id", "sku"],
    unique: true,
    predicate: Some(IndexPredicate::IsNull("retired_in")),
}
```

Import `Change` and `IndexPredicate` from `pack_db::schema`. Use the model's typed columns for the matching write. The model maps `supplier` to `supplier_id` and `retired` to `retired_in`.

```text
let policy = Conflict::on(Price::supplier()?)
    .and(Price::sku()?)?
    .where_null(Price::retired()?)?
    .replace(Price::cents()?)?;

let quote = Price::insert()?
    .set(Price::supplier()?, &supplier)?
    .set(Price::sku()?, &sku)?
    .set(Price::reference()?, &source)?
    .set(Price::cents()?, &cents)?
    .on_conflict(policy)?;
let saved = db.insert(quote)?;
```

PostgreSQL inserts a new row or replaces just the current price in one statement. The existing ID and reference survive an update. Include all ownership columns in the conflict target. Both the key and every replacement must be assigned for an update. Use `set_null` to propose an explicit NULL. Repeat `replace` for more fields. The key and predicate columns are protected. With no replacements, a conflict skips the row. `on_conflict_do_nothing` remains the shorthand for a single key.

`where_null` and `where_not_null` correspond to `IndexPredicate::IsNull` and `IsNotNull`. These are the supported partial conditions. [PostgreSQL can infer a full unique index](https://www.postgresql.org/docs/16/sql-insert.html#SQL-ON-CONFLICT) with the same key columns. On conflict, both the stored row and proposed row must satisfy the partial condition for replacement to proceed. A skipped row yields None for a single insert and contributes zero to a batch. The condition does not restrict new rows that have no conflict. Keep database constraints and authorization checks in force.

For `insert_all`, use the same policy on each row and one proposal per target. Insertions and updates both count. Before splitting a replacement batch into statements, the library rejects repeated non-NULL key tuples by comparing bound bytes after any [explicit lowercase transformations](#conditional-bids). `DuplicateConflictKey { row }` gives the zero-based index of the repeat. Explicitly out-of-scope proposals are excluded from this check. Omitted predicate values are conservatively included because the database supplies defaults. Database-specific equivalences from collations, triggers or custom types can differ from byte equality. PostgreSQL can reject collisions within a statement or apply them sequentially across statements. Normalize inputs accordingly.

### Accepting only newer versions

A supplier can send the same catalog twice or deliver older prices late. Use `if_newer` with a positive, non-null `Id` column. It adds that field to the replacements and requires the incoming version to exceed the stored version. Keep the comparison and update in one statement so a writer that waited for a lock compares against the latest stored row.

```rust
pub mod catalog_updates {
    use super::report::Price;
    use pack_db::{BuildError, Conflict, Id, Insert, Text};

    pub fn proposal(supplier: Id, sku: Text, reference: Text, cents: i64, version: Id)
        -> Result<Insert<Price>, BuildError>
    {
        let policy = Conflict::on(Price::supplier()?)
            .and(Price::sku()?)?
            .where_null(Price::retired()?)?
            .replace(Price::cents()?)?
            .if_newer(Price::version()?)?;

        Price::insert()?
            .set(Price::supplier()?, &supplier)?
            .set(Price::sku()?, &sku)?
            .set(Price::reference()?, &reference)?
            .set(Price::cents()?, &cents)?
            .set(Price::version()?, &version)?
            .on_conflict(policy)
    }
}
```

A new quote stores the supplied version. A newer quote changes cents and version together, keeping the original reference. Equal and older versions return `Ok(None)` from `db.insert`. They contribute zero to `insert_all` and no rows to `insert_all_returning`. Set the version on every input, even when the database column has a default. Do not also call `replace` on the version or use it as a conflict key or index predicate. For ordinary edits with an expected current version, use `optimistic_lock`.

A skipped quote is a successful transaction. To refresh a cache only when a price actually changed, register the [commit callback](#transaction-callbacks) only when PostgreSQL returned a row.

```rust
pub mod catalog_cache {
    use super::report::Price;
    use pack_db::{postgres::Error, Database, Id, Insert, Postgres, TransactionReport,
                  WriteError, WriteSession};

    pub fn save<C>(db: &Postgres<'_>, proposal: Insert<Price>,
                   refresh: impl FnOnce(Id) -> Result<(), C>)
        -> TransactionReport<Option<Price>, WriteError<Error>, Error, C>
    {
        db.transaction_with_callbacks(|tx| {
            let saved = tx.insert(proposal)?;
            if let Some(price) = &saved {
                let id = price.id;
                tx.after_commit(move || refresh(id));
            }
            Ok(saved)
        })
    }
}
```

Run `scripts/showcase upserts` to see a late version 3 wait for version 4 and then skip the update.

### Conditional bids

The [bid example](../crates/db/examples/upserts.rs) treats `O'Ring` and `o'ring` as the same product within one supplier's active catalog. The unique index determines which row matches. The two replacement conditions decide whether that row can change. A new product can always be inserted if it satisfies the database constraints.

```rust
pub mod bids {
    use pack_db::{model, BuildError, Conflict, Id, Text};
    use pack_db::schema::{Change, IndexKey, IndexPredicate};

    model! {
        pub struct Bid("bids") {
            pub id: Id,
            #[insert_only]
            pub supplier: Id => "supplier_id",
            pub code: Text(24) => "sku",
            pub cents: i64,
            pub version: Id,
            pub retired: Option<Id> => "retired_in",
            pub label: Option<Text>(24),
        }
    }

    pub fn active_index() -> Change {
        Change::ExpressionIndex {
            name: "active_bid",
            table: "bids",
            keys: &[IndexKey::Column("supplier_id"), IndexKey::Lower("sku")],
            unique: true,
            predicate: Some(IndexPredicate::IsNull("retired_in")),
        }
    }

    pub fn active_bid() -> Result<Conflict<Bid>, BuildError> {
        Conflict::on(Bid::supplier()?)
            .and_lower(Bid::code()?)?
            .where_null(Bid::retired()?)
    }

    pub fn better_bid() -> Result<Conflict<Bid>, BuildError> {
        active_bid()?
            .if_newer(Bid::version()?)?
            .replace_if_lower(Bid::cents()?)
    }
}
```

Include `active_index()` after creating the bids table in a migration. Pass `better_bid()?` to the insert's `on_conflict` method. PostgreSQL copies both the version and cents only when **both** conditions hold. A later, more expensive bid leaves the stored version alone. Use `active_bid()?` without replacements for either find-or-create method and explicitly set the retirement field to NULL.

| Method | Required change for the whole update |
| --- | --- |
| `replace_if_lower` | Incoming value is strictly lower |
| `replace_if_higher` | Incoming value is strictly higher |
| `replace_if_changed` | Values differ, including transitions to or from NULL |

Each method also selects its field for replacement. The two ordered comparisons use PostgreSQL ordering and skip updates when either value is NULL. Two NULLs are unchanged. A skipped update yields no returned row and adds zero to the affected count.

Use `on_lower` for a leading text expression or `and_lower` after another key. Indexes, conflict targets and `column.eq_lower(&value)` all use PostgreSQL `lower` with C collation. Batch detection folds printable ASCII on those keys only. The stored spelling is preserved on a conflict. Keep ownership columns as exact keys. This API has no Unicode case-folding or arbitrary SQL expression support.

## Find or create

Use `find_or_create` when the row usually exists. Use `create_or_find` when most calls insert. Both return the stored model and leave existing fields unchanged. Import `Creation`, `Conflict` and `Database` from `pack_db`. The [supplier example](../crates/db/examples/upserts.rs) defines `price` above its two-writer test.

```text
let proposal = price(supplier, "bolt", "new-source", 500)?
    .set_null(Price::retired()?)?;
let key = Conflict::on(Price::supplier()?)
    .and(Price::sku()?)?
    .where_null(Price::retired()?)?;

match db.find_or_create(proposal, key)? {
    Creation::Created(row) => println!("Added price {}", row.cents),
    Creation::Found(row) => println!("Kept price {}", row.cents),
}
```

An existing 125-cent quote keeps its price and source. Only the supplier, SKU and active condition determine the match. Use `.into_record()` if you only need the row. Inside a transaction, import `WriteSession` and call the same methods on `tx`. The outer transaction determines whether a creation persists.

- Back the key with a unique index. Supply every ownership column in the key. A lookup hit can bypass the insert, so it cannot verify that the index exists.
- Assign each key a non-NULL value. For a partial index explicitly set the predicate field to match `where_null` or `where_not_null`. The builder rejects missing assignments, replacement policies, `set_from` and a second conflict target before opening a connection.
- The lookup-first path reads once before attempting an insert. Both paths use a targeted `ON CONFLICT DO NOTHING RETURNING`. An insert attempt can consume a sequence value even if it skips a row. Other constraint failures still propagate.
- At [PostgreSQL Read Committed](https://www.postgresql.org/docs/16/transaction-iso.html#XACT-READ-COMMITTED), a concurrent insert can block the write. If the winner commits, a fresh statement reads the row in the same scope. If the winner rolls back, the waiting insert can succeed. Neither operation locks an existing row against later edits or deletion.
- A skipped insert followed by an empty read returns `WriteError::ConflictNotFound`. This can happen after a delete, when a row is hidden or when a broader unique index matches. Two matches return `WriteError::TooManyRows`. Read failures use `WriteError::Lookup`. Database calls wrap these in `TransactionError::Operation` when rollback succeeds. No write is automatically retried.

## One-to-one and optional relationships

The [lending example](../crates/db/examples/lending.rs) is a standalone program. Run `scripts/showcase lending` from the repository root. Its members can have one library card and borrow many books. An available book has no holder.

```text
associations! {
    pub has_one Member::card(id) => Card::owner(member);
    pub has_many Member::books(id) => Book::borrower(holder?);
}
```

Declare the parent's key as `Id`. The child field is `Id` by default. Use `holder?` for an `Option<Id>` field, even when mapped to a database column such as `holder_id`. Use `has_many` explicitly when updating earlier preview code.

- Back `has_one` with a unique foreign key. `db.child` returns `Option<Card>`. `db.child_per_parent` returns one optional slot for each member in input order. Both override the SELECT limit with the number of requested parents plus one. Multiple matches return `PreloadError::MultipleChildren` even when the supplied limit was one.
- `db.parents(&Book::borrower()?, &books, Member::select(page)?)` stores each member once. For an optional relationship, each `child_to_parent` slot is `Some(index)` into the parent rows or `None` for SQL NULL. A batch of unborrowed books issues no query. A present key without a corresponding parent remains an error. Required relationships still return plain indexes.

### Writing through a has-one association

A member can have at most one card. Give `cards.member_id` both a foreign key to `members.id` and a unique constraint. A default of `false` on `active` lets the member activate a newly issued card later. These builders use the [shelf models](#loading-a-borrower-and-card) above.

```rust
pub mod card_changes {
    use super::shelf::{Card, Member};
    use pack_db::{BuildError, Delete, Id, Insert, Update};

    pub fn issue(member: &Member) -> Result<Insert<Card>, BuildError> {
        Member::card()?.insert(member)
    }

    pub fn activate(member: &Member, number: Id) -> Result<Update<Card>, BuildError> {
        Member::card()?.update(member)?
            .filter(Card::number()?, &number)?
            .set(Card::active()?, &true)
    }

    pub fn revoke(member: Id, number: Id) -> Result<Delete<Card>, BuildError> {
        Member::card()?.delete_by_key(member)?.filter(Card::number()?, &number)
    }
}
```

Submit each statement with `db.insert`, `db.update` or `db.delete`. For a single transaction use those methods on `tx`. The builders perform no reads.

- **Issue** with `insert(&member)` when the member is loaded. A deleted member causes a foreign key error. Use `insert_by_key(id)` to copy the ID from a matching member in one statement. A missing member then returns `Ok(None)`.
- **Handle duplicates** explicitly. An existing card causes a unique violation. To skip a duplicate and keep the current card, add `.on_conflict_do_nothing(Card::member()?)?` before execution. The caller can choose a replacement policy for specific fields via [upserts](#upserts).
- **Edit or remove** the current card with `update(&member)` or `delete(&member)`. With only the member ID, use `update_by_key(id)` or `delete_by_key(id)`. A parent alone selects whichever card exists at execution time. Include the card number as above if the action applies only to that card. A missing or replaced card then returns `Ok(None)`.

Authorize the parent in application code. The builder protects the foreign key from reassignment. Deleting the child leaves its parent intact. [Lending](../crates/db/examples/lending.rs) replaces a card inside a transaction, rejects requests for the old number and rolls back to the original active card.

## Many-to-many reads

[Declare a join model](../crates/db/examples/lending.rs) with a required key to each endpoint and a composite primary key. The model owns its own data. In the lending program, removing one reading-list entry leaves the member and book untouched.

```text
let list = Member::readings()?.through(Reading::book()?);
let books = db.through(&list, &members, order, Book::select(page)?)?;
let selected = books.get(member.id);
```

Here `order` is a `Select<Reading>`. Filter and order this shared page of links explicitly. The second query fetches each distinct book once. `get` returns borrowed books in first-link order, an empty vector for a member without matches, or None for an unrequested member. `targets()` exposes the distinct rows in target-query order. For the inverse, use `Book::readings()?.through(Reading::member()?)`.

There are at most two SELECTs. Empty parent sets skip both. Empty link results skip the target query. These independent reads do not share a snapshot. Each query has 15 filter bindings available, including its own filters. Limit the number of distinct keys accordingly and allow space for all targets. A missing target, including one removed by a target filter, fails the load. Page limits apply to the entire batch.

### Mixing UUID and integer keys

In [Lending](../crates/db/examples/lending.rs), a shelf has a generated UUID, a book has a numeric ID and a placement links them. Run `scripts/showcase lending` to follow a book onto two shelves. The schema makes `(shelf_id, book_id)` the primary key of the join table. Each column references the matching endpoint.

```rust
pub mod shelves {
    use pack_db::{associations, model, BuildError, Id, Through, Uuid};

    model! { pub struct Shelf("shelves") { pub id: Uuid } }
    model! { pub struct Book("books") { pub id: Id } }
    model! {
        pub struct Placement("placements") {
            pub shelf_id: Uuid,
            pub book_id: Id,
            pub featured: bool,
        }
    }
    associations! {
        pub has_many Shelf::placements(id: Uuid) => Placement::shelf(shelf_id);
        pub has_many Book::placements(id) => Placement::book(book_id);
    }

    pub fn books() -> Result<Through<Shelf, Placement, Book, Uuid, Id>, BuildError> {
        Ok(Shelf::placements()?.through(Placement::book()?))
    }

    pub fn shelves() -> Result<Through<Book, Placement, Shelf, Id, Uuid>, BuildError> {
        Ok(Book::placements()?.through(Placement::shelf()?))
    }
}
```

The last two parameters are the owner key and the target key. Both default to `Id`. Pass `books()?.attach_by_keys(shelf_id, book_id)?` to an insert. In the other direction, `shelves()?.replace_by_keys(db, book_id, &shelf_ids)` returns a `ReplaceResult<Error, Uuid>`. Each list in the result contains shelf UUIDs. Links retained by a replacement keep their `featured` flag. Both foreign keys must be required. Choose a single direction for concurrent replacements so all writers lock the same owner.

## Many-to-many writes

A pin belongs to a member's reading list. Two people can save the same book and pin it independently. Add `pinned` to the join table with a default of `false`, foreign keys to both endpoints and a primary key on `(member_id, book_id)`. Use the [request models](#nested-preloads) above to change one entry at a time.

```rust
pub mod reading_list {
    use super::requests::{Book, Member, Reading};
    use pack_db::{WriteError, WriteSession};

    pub fn add<S: WriteSession>(tx: &mut S, member: &Member, book: &Book)
        -> Result<Option<Reading>, WriteError<S::Error>>
    {
        let list = Member::readings()?.through(Reading::book()?);
        let entry = list.attach(member, book)?.on_conflict(list.link_key()?)?;
        tx.insert(entry)
    }

    pub fn pin<S: WriteSession>(tx: &mut S, member: &Member, book: &Book)
        -> Result<Option<Reading>, WriteError<S::Error>>
    {
        let list = Member::readings()?.through(Reading::book()?);
        tx.update(list.update_link(member, book)?.set(Reading::pinned()?, &true)?)
    }

    pub fn remove<S: WriteSession>(tx: &mut S, member: &Member, book: &Book)
        -> Result<Option<Reading>, WriteError<S::Error>>
    {
        let list = Member::readings()?.through(Reading::book()?);
        tx.delete(list.detach(member, book)?)
    }
}
```

Each function issues one statement on the join table. The same `list` can build any number of writes and also works with `db.through`.

- `add` returns the new entry or `None` if the pair exists. The existing pin survives a retry. Omit `on_conflict` to report a duplicate as an error. To return an existing entry, use `tx.find_or_create(list.attach(member, book)?, list.link_key()?)`.
- `pin` and `remove` return the affected entry or `None` for a missing pair. The builder protects both foreign keys from reassignment and requires both in any conflict target. Detaching deletes only the join row.
- Given IDs, use `attach_by_keys`, `update_link_by_keys` or `detach_by_keys` in traversal order. These bind both IDs directly. An insert with a missing endpoint fails the foreign key constraint. Authorize access to both endpoints before submitting a write. Use loaded records when possible so the compiler can catch a reversed pair of different model types.

Run [Lending](../crates/db/examples/lending.rs) with `scripts/showcase lending` to check the shared book, independent pins, reverse traversal and rollback with PostgreSQL.

## Replacing a reading list

Use `replace` when the caller knows the **entire desired collection**. If Grace has pinned book 1 and saved book 2, submitting books 3 and 1 removes the link to 2, adds 3 with its default pin and leaves 1 pinned. A second request with books 1 and 3 performs no writes. Passing `&[]` clears her links. No book is deleted.

```rust
pub mod reading_lists {
    use super::requests::{Book, Member, Reading};
    use pack_db::{postgres::Error, BuildError, Postgres, ReplaceResult, Through};

    pub fn reading_list() -> Result<Through<Member, Reading, Book>, BuildError> {
        Ok(Member::readings()?.through(Reading::book()?))
    }

    pub fn save(db: &Postgres<'_>, list: &Through<Member, Reading, Book>,
                member: &Member, books: &[Book]) -> ReplaceResult<Error> {
        list.replace(db, member, books)
    }
}
```

- `replace` takes the IDs from loaded records. Use `list.replace_by_keys(db, member_id, &book_ids)` for IDs. Both run one transaction. The returned `LinkChanges` groups target IDs into `added`, `removed` and `retained`, each in ascending order. Duplicate input fails with `ReplaceError::DuplicateTarget`.
- Inside an existing transaction, use `list.replace_in(tx, member_id, &book_ids)?`. Propagate failures out of the transaction so earlier changes roll back. A commit error may leave the outcome uncertain. Check the stored set before attempting another write.
- Authorize the owner and all desired targets. Require a unique owner key, immediate foreign keys, a unique non-null pair on the link and full visibility of that owner's links. An absent owner fails even when clearing an empty list. For a partial edit, use [single-link writes](#many-to-many-writes). A filtered page is unsafe as replacement input.
- On PostgreSQL, replacements require Read Committed. They lock the owner even for an empty list, then read the current links in ordered, locked pages of 64. The next writer for that owner sees the previous commit. The last successful replacement determines the set. Use the same owner and traversal direction for competing replacements. This does not detect a stale client or coordinate arbitrary SQL, reverse-direction writes or triggers that change membership.
- The operation holds both sets of IDs in memory and issues one write per changed link. Keep the submitted collection within your application's size limits.

Run `scripts/showcase lending` to observe two competing writers and a failed update that restores Grace's original pins.

## Scoped deletes

```text
let remove = Book::delete(Book::id()?, &book.id)?
    .filter(Book::holder()?, &member.id)?
    .optimistic_lock(Book::version()?, book.version)?;
let deleted = db.delete(remove)?;
```

Choose a unique scope and supply all ownership conditions explicitly. A delete has no unfiltered constructor or assignments. The lock compares the version without incrementing it. A match returns the removed model via RETURNING. A missing row, wrong holder or stale version returns `None`. [Lending](../crates/db/examples/lending.rs) uses [`delete_checked`](#checked-writes) to distinguish a stale version from a book outside the member’s scope. No automatic cascades or retries run in the library. Database foreign keys still apply. A second returned row aborts the connection and its transaction. Use `tx.delete` to compose the operation with other changes and propagate errors from the callback.

## Field rules

Run `cargo run --offline -p pack_db --example models` to try the [loan form](../crates/db/examples/models.rs). The same rules run when casting inputs, assigning values through generated columns and decoding records, including RETURNING.

```text
use pack_db::validate::{format, inclusion, range};
use pack_db::{model, Text};

model! {
    pub struct Loan("loans") {
        #[validate(format("card_number", |s| s.len() == 6 && s.iter().all(u8::is_ascii_digit)))]
        pub card: Text(6),
        #[validate(range(1..=28))]
        pub days: i64,
        #[validate(inclusion(&["desk", "locker"]))]
        pub pickup: Text(6),
    }
}
```

Scalar parsing and text bounds run first. Stack rules in declaration order. The first failure for each field wins. An omitted optional input or a SQL NULL on an optional field skips these checks. For a custom rule, pass a function accepting a reference to the present value and returning `Result<(), FieldCode>`. Keep it deterministic. Adding a stricter rule can make existing rows unreadable, so check stored values first.

| Rule | Error key | Translation data |
| --- | --- | --- |
| `format` checks all printable ASCII bytes with a supplied predicate | `invalid_format` | Static rule name |
| `range` checks an inclusive signed integer interval | `out_of_range` | Configured minimum and maximum |
| `inclusion` checks an exact case-sensitive text match | `not_included` | Use the field to select a message |

Use `error.field` and `error.code.key()` to look up a message in the application. Match on `FieldCode::OutOfRange { min, max }` to interpolate bounds. The built-in errors do not contain the rejected input. Callers with exhaustive matches on earlier preview versions must handle the three new variants. [Dispatch](../examples/dispatch/src/output.rs) keeps its public `invalid_value` response for an unknown status or priority.

These rules apply to generated model columns. Cast external filter values before building a SELECT. Keep database constraints in the migration so other writers observe the same invariants.

## Casting and database errors

Keep HTTP decoding in the application. Pass the decoded key/value pairs to `cast!`. The field list is the complete allowlist for that operation. For example, [Dispatch](../examples/dispatch/src/input.rs) constructs its write input with the following expression.

```text
cast!(Ticket { title, priority }, &fields(body)? => NewTicket { title, priority })
```

The result is a `Changeset<NewTicket>`. All listed fields are required, including any nullable model fields listed here. Unknown keys return a generic form error. Repeating a known key returns a field error. Only model field names are accepted, even when the underlying database column has a different name. Once the keys pass, scalar and domain errors accumulate in declaration order. The expression on the right runs only on success. It receives typed values.

For a raw body, [Notes](../examples/notes/src/model.rs) uses `Note::body()?.cast(bytes)`. For optional input, `Params::new` takes decoded pairs and permitted names. `params.optional(Ticket::status()?)` returns None for omission and an error for an invalid present value. The application decides how to handle a missing field. Use `set_null` explicitly when clearing a column.

Validation cannot prevent two sessions choosing the same name. Declare the exact unique rule on the insert and let PostgreSQL decide.

```text
let create = Project::insert()?
    .set(Project::name()?, &name)?
    .constraint(ConstraintKind::Unique, Project::name()?, "projects_name_key")?;
let project = tx.insert(create)?;
```

A matching immediate rejection becomes `WriteError::Field` with the model field and `FieldCode::Constraint(kind)`. Propagate the error to roll back. With the automatic transaction, look for `TransactionError::Operation(WriteError::Field(error))`. [Dispatch](../examples/dispatch/src/store.rs) returns a 409 for a taken name. A foreign key, check or exclusion rule uses the same API. Run `scripts/showcase constraints` for a [standalone consumer](../crates/db/examples/constraints.rs) with all four cases.

The adapter matches the SQLSTATE category, schema, table and exact constraint name. Use the same lowercase identifier grammar as the model, with up to 64 distinct named rules per write. Unknown, mismatched and missing metadata stays an adapter failure. Deferred failures at commit stay commit errors. Handle rollback and commit errors separately. `on_conflict_do_nothing` suppresses a targeted rejection, so a skipped insert still returns None. Keep server text, object names and submitted values out of public responses.

## Row locks

Run `scripts/showcase locks` to watch two workers claim jobs in the [queue example](../crates/db/examples/locks.rs). Use `LockingSession` when a decision depends on a row that must stay available until you update it. For edits made across HTTP requests, use the [version checks in Notes](../examples/notes/src/model.rs) and [Dispatch](../examples/dispatch/src/store.rs). Holding a database transaction open while someone edits a record would block other writers.

```text
let claimed = db.transaction(|tx| {
    let jobs = pending(queue)?;
    let next = tx.lock_first(jobs, RowLock::for_update().skip_locked())
        .map_err(WriteError::Lookup)?;
    match next {
        Some(job) => assign(tx, job, worker),
        None => Ok(None),
    }
})?;
```

Import `Database`, `LockingSession`, `RowLock` and `WriteError` from `pack_db`. Here `pending` filters by queue and missing worker, then orders by ID. `assign` updates the selected ID in the same queue on the same session. Process the job only after commit succeeds. A durable queue also needs recovery for workers that stop after committing a claim.

- `tx.lock_first(query, mode)` requires an explicit order and caps the read at one record. Include a unique tie breaker. `tx.lock(query, mode)` returns a bounded page. Both preserve the original conditions, parameter order and model decoder.
- Locks survive until commit or rollback. Rolling back to a savepoint releases row locks acquired after that mark. Ordinary reads can still see the last committed version.
- Waiting is the default. `.nowait()` fails immediately on a conflicting row lock. `.skip_locked()` omits locked rows. A worker that finds no available job may still have pending jobs in its queue. Neither option bypasses table locks.

| PostgreSQL mode | Concurrent row locks allowed from other transactions |
| --- | --- |
| `RowLock::for_update()` | None |
| `RowLock::for_no_key_update()` | Key share |
| `RowLock::for_share()` | Share and key share |
| `RowLock::for_key_share()` | Key share, share and no key update |

Use `tx.set_lock_timeout(Duration::from_millis(100))` to bound each lock acquisition in this transaction, including writes. The loopback driver accepts whole milliseconds from 1 to 2999. A zero or fractional value is rejected locally. Multiple waits can still exceed the three-second socket timeout. Keep transactions short and acquire locks in a consistent order.

[PostgreSQL](https://www.postgresql.org/docs/16/explicit-locking.html#LOCKING-ROWS) can reject either a timed-out lock or a NOWAIT request with SQLSTATE 55P03. Match `FetchError::Adapter(postgres::Error::LockNotAvailable)` for a locked read or `WriteError::Adapter(postgres::Error::LockNotAvailable)` for a write. Exhaustive matches on the driver error need the new variant. Propagate it for a full rollback or wrap an expected conflict in a [savepoint](#savepoints) before trying another job. A deadlock requires rolling back the whole transaction.

### Statement timeouts

Use `tx.set_statement_timeout(Duration::from_millis(500))?` to give **each subsequent statement** in the transaction a PostgreSQL execution budget. Acceptable values are whole milliseconds from 1 through 2999. A [statement timeout](https://www.postgresql.org/docs/16/runtime-config-client.html#GUC-STATEMENT-TIMEOUT) includes lock waits. Set a shorter lock timeout when you want to distinguish lock contention early.

| Error | What happened |
| --- | --- |
| `PoolQueueFull` | The pool refused a caller because the queue was full. |
| `PoolTimeout` | The caller ran out of time to check out a connection. |
| `LockNotAvailable` | A lock wait exceeded its own budget or NOWAIT found a conflict. |
| `QueryCanceled` | PostgreSQL returned [57014](https://www.postgresql.org/docs/16/errcodes-appendix.html) for a statement timeout or another cancellation. |

The [worker example](../crates/db/examples/locks.rs) sets the timeout inside a savepoint. A blocked read is canceled. Rolling back to the mark restores the previous setting and lets the worker claim a different job. Outside a savepoint, roll back the transaction. The driver never retries the statement. The query log records `SetStatementTimeout` for the control and `QueryCanceled` for the rejected statement.

Each cursor fetch has a separate budget. Connection setup, client work and the overall transaction can take longer. Socket failure during commit can still leave the outcome unknown.

### Canceling a running operation

Use a [statement timeout](#statement-timeouts) for a fixed deadline. For caller-initiated cancellation, derive a client for one request. Its listener receives a fresh `CancelToken` on each checkout. Keep the original client for unrelated requests.

```rust
pub fn cancellable_read<Q: pack_db::ReadQuery>(
    db: &pack_db::Postgres<'_>,
    query: Q,
    send: std::sync::mpsc::Sender<pack_db::postgres::CancelToken>,
) -> Result<Vec<Q::Output>, pack_db::FetchError<pack_db::postgres::Error>> {
    use pack_db::Database;
    let worker = db.with_cancel_listener(move |token| {
        let _ = send.send(token);
    });
    worker.all(query)
}
```

On the receiving thread call `token.cancel_query()` while the operation is running. Registration happens synchronously after checkout and before execution. Forward the handle promptly. Waiting for a result or taking another pool slot inside the listener can stall the worker.

A standalone read or `explain` gets its own handle. An operation that performs multiple checkouts, such as a preload, delivers a new handle for each. A typed `db.update(...)` runs in its own transaction and rolls back on cancellation. If you already have a transaction, `tx.cancel_token()?` gives you the same handle the listener received.

The [queue example](../crates/db/examples/locks.rs) calls `peer.cancel_token()` before sending the worker to wait on a row lock. Both pool slots are busy. Cancellation uses a short-lived connection to the same endpoint and needs no pool slot.

| Result from the requesting thread | What the worker should expect |
| --- | --- |
| `Ok(false)` | No request was sent. The transaction was idle, finished, handling transaction control or already targeted. A request made while idle does not queue up. |
| `Ok(true)` | The [PostgreSQL cancellation exchange](https://www.postgresql.org/docs/16/protocol-flow.html#PROTOCOL-FLOW-CANCELING-REQUESTS) completed. Check the worker's result for `QueryCanceled` to confirm interruption. |
| `Err(error)` | Delivery was uncertain. The worker still needs to finish or time out. |

**Roll back an explicit transaction after a cancellation attempt.** If the operation succeeds during the race, the transaction returns `TransactionAborted` and refuses commit. Other failures keep their original error. A standalone read may still succeed. The driver retires the targeted connection in either case. For recovery inside a savepoint, use a [server deadline](#statement-timeouts).

All handles from one transaction target whichever operation is running in it when the request arrives. Discard them when the transaction ends. They cannot reach a later borrower of the same socket. A stream visitor runs to the end of its current callback. The driver never interrupts commit, rollback or savepoint control. A server that omits its startup cancellation key returns `Error::Unavailable` from `cancel_token()`.

## Named transaction steps

Use `db.plan` when several operations commit together and you need to know which one failed. [Notes](../examples/notes/src/model.rs) writes a note and appends a revision. [Dispatch](../examples/dispatch/src/store.rs) follows a ticket change with its activity. Both check the returned rows inside the same transaction.

Here is the core of the ticket workflow. The first callback returns the ticket. The second borrows it to record the activity. The caller gets the ticket after commit.

```text
repo.plan("move_ticket", write)
    .tap("append_activity", record)
    .run()
```

The following Notes example puts the first two steps in a reusable helper. A caller adds a third step that selects the return value.

```rust
pub mod note_plan {
    use pack_db::postgres::{Error, PgTransaction};
    use pack_db::{
        associations, model, BuildError, Database, Id, PlanResult, PlanSteps,
        Postgres, Text, TransactionPlan, WriteError, WriteSession,
    };

    model! { pub struct Note("notes") { pub id: Id, pub body: Text(256), pub version: Id } }
    model! {
        pub struct Revision("note_revisions") {
            pub note: Id => "note_id",
            pub version: Id,
            pub body: Text(256),
        }
        keys { pub identity(note, version); }
    }
    associations! { pub has_many Note::revisions(id) => Revision::owner(note); }

    #[derive(Debug)]
    pub enum Failure {
        Write(WriteError<Error>),
        UnexpectedRow,
    }

    impl From<BuildError> for Failure {
        fn from(error: BuildError) -> Self { Self::Write(WriteError::Build(error)) }
    }

    impl From<WriteError<Error>> for Failure {
        fn from(error: WriteError<Error>) -> Self { Self::Write(error) }
    }

    pub fn create<'a>(db: &'a Postgres<'a>, body: Text)
        -> TransactionPlan<'a, Postgres<'a>, impl PlanSteps<PgTransaction, Output = Note, Error = Failure>>
    {
        db.plan("create_note", move |tx| {
            let insert = Note::insert()?.set(Note::body()?, &body)?;
            let note = tx.insert(insert)?.ok_or(Failure::UnexpectedRow)?;
            if note.body != body || note.version.get() != 1 {
                return Err(Failure::UnexpectedRow);
            }
            Ok(note)
        })
        .tap("append_revision", |tx, note| {
            let identity = Revision::identity()?;
            let insert = Note::revisions()?.insert_with_key(note, &identity, note.version)?
                .set(Revision::body()?, &note.body)?;
            let row = tx.insert(insert)?.ok_or(Failure::UnexpectedRow)?;
            if identity.value(&row)? != (note.id, note.version) || row.body != note.body {
                return Err(Failure::UnexpectedRow);
            }
            Ok(())
        })
    }

    pub fn save(db: &Postgres<'_>, body: Text) -> PlanResult<Id, Failure, Error> {
        let plan = create(db, body).then("return_id", |_, note| Ok(note.id));
        assert_eq!(plan.names(), ["create_note", "append_revision", "return_id"]);
        plan.run()
    }
}
```

- `tap` borrows the prior result. A successful history insert passes the same note forward. `then` takes ownership and can change the result type. To carry several values forward, return a tuple or struct. All steps use one application error type.
- Call `names()` or `validate()` offline. Validation checks the names only. Choose unique static names of 1–63 bytes starting with a lowercase ASCII letter or underscore, followed by those characters or digits. Keep request data out of names. Leave the plan type inferred for inline use. A helper can return an extensible plan with `impl PlanSteps` as above.
- `run()` consumes the plan. Use `run_at(Isolation::RepeatableRead)` for [explicit isolation](#transaction-isolation). Each operation receives the same mutable session. A separate call on `db` opens another connection. Both `tap` and `then` happen **before commit**. Keep external side effects outside the plan.

| Failure | Meaning |
| --- | --- |
| `TransactionError::Operation(PlanError::InvalidName { index })` or `DuplicateName { name }` | Validation failed before opening a connection. Positions start at zero. |
| `TransactionError::Begin(error)` | No step ran. |
| `TransactionError::Operation(PlanError::Step { name, error })` | That step returned an error. Later steps were skipped and rollback succeeded. |
| `TransactionError::Rollback { operation, rollback }` | Rollback failed. Inspect both the named operation and the driver error. |
| `TransactionError::Commit(error)` | All steps succeeded, but the commit failed or its outcome is unknown. Reconcile durable state before retrying. |

A plan never replays steps. Return an error to abort. For example, an `Ok(None)` from a scoped update counts as success until you convert it to a domain error. Run `scripts/showcase notes` for a [three-step example](../crates/db/examples/transaction.rs) that verifies a duplicate revision undoes both prior inserts.

## Testing with rollback

Use `db.sandbox` when a test needs real database behavior and should leave the original rows intact. It opens a dedicated transaction, runs your callback once, checks pending constraints, then rolls back. A successful test can return a value without inventing an application error to cancel a write.

The [Notes plan above](#named-transaction-steps) can run unchanged in a test. Use a fresh instance of the plan each time. This example also shows how to test a single write directly.

```rust
pub fn test_note_writes(db: &pack_db::Postgres<'_>) {
    use note_plan::Note;
    use pack_db::{Database, PageLimit, Text, WriteSession};

    let body = Text::parse(b"Test note", 256).unwrap();
    let note = note_plan::create(db, body).sandbox().unwrap();
    let mut lookup = Note::select(PageLimit::new(1).unwrap()).unwrap();
    lookup.eq(&Note::id().unwrap(), &note.id).unwrap();
    assert!(!db.exists(lookup).unwrap());

    let change = Note::insert().unwrap().set(Note::body().unwrap(), &note.body).unwrap();
    let saved = db.sandbox(|tx| tx.insert(change)).unwrap().unwrap();
    assert_eq!(saved.body, note.body);
}
```

- Keep all work that must roll back on the supplied `tx`. A released [savepoint](#savepoints) still belongs to the sandbox. A separate call on `db` uses another connection and can commit independently. Import `TransactionIsolation` to choose a level with `db.sandbox_at(Isolation::RepeatableRead, ...)`.
- PostgreSQL checks deferred constraints with [`SET CONSTRAINTS ALL IMMEDIATE`](https://www.postgresql.org/docs/16/sql-set-constraints.html) after a successful callback. Run `scripts/showcase constraints` to see an [overlapping reservation](../crates/db/examples/constraints.rs) return a row and then fail validation. This also prevents an ignored statement rejection from passing the test on an aborted session.
- `SandboxError::Begin` means the callback never ran. `Operation` retains the original error, including a failed plan step. Invalid plan names fail before opening a connection. `Check` identifies validation failure. For both `Operation` and `Check`, inspect `rollback` for a second error. `SandboxError::Rollback` means only cleanup failed. A panic drops the session without confirming rollback to the caller.
- Use isolated test databases. Like [Ecto's sandbox](https://hexdocs.pm/ecto_sql/Ecto.Adapters.SQL.Sandbox.html) and [Rails transactional tests](https://guides.rubyonrails.org/testing.html#transactions), this pattern scopes cleanup to the test transaction. Here ownership is explicit through a mutable borrow. Other processes and connections do not join automatically. [Sequence values](https://www.postgresql.org/docs/16/functions-sequence.html) can advance and external side effects survive. Use a disposable database with real commits to test after-commit callbacks, commit-time failures and cross-connection behavior.

Run `scripts/showcase notes` for the [working example](../crates/db/examples/transaction.rs). The harness checks the final notes and revisions with an independent SQL connection.

## Transaction callbacks

Suppose a search index needs the ID of a newly committed note. Save the note and its first revision together. Schedule indexing only after both writes commit. The callback can borrow an index client or move an ID into its closure. It cannot keep the transaction session.

```rust
pub mod indexed_notes {
    use super::note_plan::{Failure, Note, Revision};
    use pack_db::{postgres::Error, Database, Id, Postgres, Text, TransactionReport, WriteSession};

    pub fn create<C>(db: &Postgres<'_>, body: Text,
                     index: impl FnOnce(Id) -> Result<(), C>)
        -> TransactionReport<Id, Failure, Error, C>
    {
        db.transaction_with_callbacks(|tx| {
            let insert = Note::insert()?.set(Note::body()?, &body)?;
            let note = tx.insert(insert)?.ok_or(Failure::UnexpectedRow)?;
            let revision = Note::revisions()?.insert(&note)?
                .set(Revision::version()?, &note.version)?
                .set(Revision::body()?, &note.body)?;
            tx.insert(revision)?.ok_or(Failure::UnexpectedRow)?;
            let id = note.id;
            tx.after_commit(move || index(id));
            Ok(id)
        })
    }
}
```

Inspect **both** fields of the returned report. `report.result` is the ordinary transaction result. A committed note still returns `Ok(id)` if indexing fails. Handle `report.callback_errors` separately. Each failure is tagged `AfterCommit` or `AfterRollback` and carries the error returned by that callback. Repeating a successful insert to repair an index can create duplicate notes.

Use `tx.after_rollback(|| ...)` for cleanup. Within a [savepoint](#savepoints), register callbacks on the child handle passed to `tx.savepoint`. For [explicit isolation](#transaction-isolation), import `TransactionIsolation` and call `db.transaction_with_callbacks_at(level, op)`.

| Event | What runs |
| --- | --- |
| Outermost commit succeeds | Commit callbacks in registration order, including released children |
| Outer operation returns an error and rollback succeeds | Rollback callbacks for the outer scope and released children |
| Savepoint releases successfully | Both queues move to the parent and wait for its outcome |
| Savepoint rolls back and releases successfully | Child rollback callbacks run immediately, even if the parent later commits |
| Savepoint cleanup fails | Propagate the error. Child cleanup waits for a confirmed enclosing rollback |
| Driver confirms a commit rejection, such as a serialization failure | Rollback callbacks run. The result remains `TransactionError::Commit` |
| Begin fails, outer rollback fails or commit outcome is uncertain | Neither pending queue runs. Reconcile uncertain writes before retrying |

The PostgreSQL adapter treats constraint, serialization, deadlock, lock availability and explicit server rejections as definitive commit failures. It suppresses pending callbacks on `UnknownOutcome` and on `TransactionAborted`, which can also mean the session closed before sending COMMIT. Always propagate unexpected statement and savepoint errors so the outer transaction can request an explicit rollback.

Callbacks run synchronously, once per registration. A returned error is recorded and later callbacks still run. A panic stops dispatch. On Rattle it aborts the process. Process termination can lose pending work. For reliable delivery, persist an outbox entry in the same transaction and process it independently. Keep callbacks short. Savepoint cleanup may run while the outer transaction still holds locks.

Run `scripts/showcase notes` to see a [failed callback after a successful commit](../crates/db/examples/transaction.rs). Run `scripts/showcase isolation` for a [rejected commit](../crates/db/examples/isolation.rs).

## Transaction isolation

Run `scripts/showcase isolation` to try the [on-call roster](../crates/db/examples/isolation.rs). Two responders each see a colleague available. If both go off duty, nobody remains on call. Updating different rows means a version check on each row alone cannot protect the roster.

Import `TransactionIsolation` and `Isolation` from `pack_db`. Choose the level once for the entire callback. Read and write through `tx` so the decision and the change use the same connection.

```text
let outcome = db.transaction_at(Isolation::Serializable, |tx| {
    let count = tx.count_all(on_call).map_err(WriteError::Lookup)?;
    if count < 2 {
        return Ok(None);
    }
    tx.update(step_down)
});
```

Here `on_call` selects all active responders and `step_down` targets the current responder. Use `Session` for reads and `WriteSession` for writes. Every writer making the same decision must participate in the isolation policy. Act on the result only after a successful commit.

| Level | What happens in the roster |
| --- | --- |
| `ReadCommitted` | The second count sees a colleague's newly committed change. |
| `RepeatableRead` | The second count sees the original snapshot. Updating a row changed since that snapshot fails. Different rows can still change independently. |
| `Serializable` | Two responders try to sign off from the same shift. PostgreSQL rejects one of the conflicting transactions. |

Plain `db.transaction` and `db.begin` keep the server default. Use `db.begin_at(level)` for explicit ownership and consume the session with `commit` or `rollback`. Savepoints inherit the outer level. Calling a method on `db` from inside a callback opens a separate connection.

A serialization failure can surface during a statement or at commit. The example checks both. The callback runs at most once. If your application can safely retry a confirmed serialization failure, [repeat the entire transaction](https://www.postgresql.org/docs/16/mvcc-serialization-failure-handling.html), including all decision-making reads. Keep external actions outside the callback. Reconcile an unknown commit outcome against durable state before deciding what to do.

## Savepoints

A savepoint lets a transaction try a group of writes and undo just that group. Import `SavepointSession` alongside `Database` and `WriteSession`. Run `scripts/showcase constraints` for the [booking example](../crates/db/examples/constraints.rs). It keeps the setup slot, tries two preferred slots together and takes a backup when the second slot is occupied.

```text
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
```

A successful callback releases its savepoint. The outer transaction still owns the commit. A parent cancellation undoes every child write, even if that child succeeded. Call `tx.savepoint` on the borrowed session. Calling `db.transaction` again would open another connection.

Return errors with `?` so the library can undo all changes in the group. Only `SavepointError::Operation` confirms the group was rolled back and the mark released. Handle expected failures specifically. Propagate unexpected failures to the transaction owner.

| Error | Outcome |
| --- | --- |
| `Begin` | The group could not start. Its callback never ran. |
| `Operation` | The callback failed and cleanup succeeded. The parent can continue. |
| `Rollback` | Recovery failed. Both the callback and driver errors are preserved. |
| `Release` | Release failed. The error includes the callback error if there was one. |

An incomplete scope prevents commit. PostgreSQL deadlocks and serialization failures require a full rollback here. A broken connection cannot recover. The library never retries a callback. Keep external effects outside the transaction. Sequence values can still be consumed.

Use ordinary transactions when all writes must succeed together. The ticket and its history in [Dispatch](../examples/dispatch/src/store.rs) and note revisions in [Notes](../examples/notes/src/model.rs) stay atomic.

## Tracking edits to a loaded record

A [tracked edit](../crates/db/model/src/write.rs) compares assignments with the original typed values. Pass a unique key from the record. No additional SELECT runs. With `#[lock_version]`, the editor checks the version read with the record. For a model without the attribute, add `.optimistic_lock(Ticket::version()?)?` to choose the counter explicitly.

```text
let edit = ticket.edit(Ticket::id()?)?
    .set(Ticket::title()?, &new_title)?;

if let Some(update) = edit.into_update() {
    let changed = db.update(update.filter(Ticket::project()?, &project_id)?)?;
    // A missing row or mismatched project or version returns None.
}
```

Use `edit.has_changes()` or `edit.changed(&Ticket::title()?)` before consuming the edit. Assigning the original value removes a pending change. Clearing an originally absent optional value with `set_null` also removes it. The editor protects the scope key and any enabled version field. After `edit.into_update()`, the update still rejects assignments to the key, even through another field mapped to the same column. Manual columns need `read_with` to read the original field.

`edit.into_update()` returns None if nothing changed. That avoids the write and version bump. It does not establish whether the stored row is current. Use the [explicit scoped update](#typed-writes-and-associations) for a request that must check its expected version against the database even if its value is unchanged. The [book consumer](../crates/db/examples/migrations.rs) exercises both paths.

## From one record to a project board

[Dispatch](../examples/dispatch) uses three related records. It depends on [pack_db](../crates/db) for database access. The [model library](../crates/db/model) owns checks for positive IDs and bounded text, row access, changesets, typed queries and schema declarations. The [wire client](../crates/db/pg_wire) owns PostgreSQL messages, row caps and session state. The [PostgreSQL module](../crates/db/src/postgres.rs) joins them. Both lower-level libraries remain usable independently.

The [application store](../examples/dispatch/src/store.rs) owns the queries. It updates the matching version and inserts a history row before committing. The [schema](../examples/dispatch/src/migrations/001_dispatch.sql) rejects duplicate versions of the same ticket and restricts the service role to specific write columns. A fresh read distinguishes stale edits from missing records. The application never automatically repeats a write. Lists use keyset pagination and enforce the same ten-row limit in SQL and at the adapter boundary.

These APIs validate parameter representations and decoded results at runtime. They do not type-check SQL against the database schema. The application owns query semantics, permission checks and placeholder order in hand-written statements.

## Schema migrations

[Active Record](https://guides.rubyonrails.org/active_record_migrations.html) records a version after the migration succeeds. [Ecto](https://hexdocs.pm/ecto_sql/Ecto.Migrator.html) exposes explicit targets and locks migration runs. [SQLx](https://docs.rs/sqlx/latest/sqlx/migrate/struct.Migrator.html) checks previously applied migrations. Rattle Pack uses these behaviors in the existing `Database` API. Applications declare a contiguous series starting at one, using static SQL or [typed schema changes](#typed-schema-changes). Each call obtains the lock, checks the complete history and commits its pending batch as one unit.

[Ecto.Migration](https://hexdocs.pm/ecto_sql/Ecto.Migration.html) puts table and index operations in explicit order. [Active Record TableDefinition](https://api.rubyonrails.org/classes/ActiveRecord/ConnectionAdapters/TableDefinition.html) groups typed columns, references and constraints with their table. Rattle Pack combines these ideas. Application record decoding stays separate from a versioned schema so later model edits cannot silently rewrite a past migration.

```rust
use pack_db::schema::{Change, Column, Kind, Table, Text};
use pack_db::{Database, Migration, Postgres, PostgresSchema};

fn main() {
    let books = Table::new("books")
        .add("id", Kind::Identity)
        .add("title", Text::new().printable(128));
    let author = Column::new("author", Text::new()).nullable();
    let changes = [
        Migration::schema(1, "books", PostgresSchema, &[Change::CreateTable(books)]).unwrap(),
        Migration::schema(2, "author", PostgresSchema, &[Change::AddColumn("books", author)]).unwrap(),
    ];
    // Run only in the disposable sandbox with a dedicated migration user.
    let db = Postgres::new(5432, "pack", "postgres").unwrap();
    let status = db.migration_status(&changes).unwrap();
    for entry in status.pending() {
        println!("Pending {} {}", entry.version, entry.name);
    }
    let report = db.migrate(&changes).unwrap();
    println!("Applied {}. Now at {}", report.applied().len(), report.current());
}
```

Run `scripts/showcase migrations` for the [complete consumer](../crates/db/examples/migrations.rs). It uses `db.migrate_to(&changes, 1)` to stop at an inclusive version, writes a book and applies the next version. It also checks a failing batch, history drift and recovery. It keeps the installed scripts intact and uses typed changes for a later version.

- `migration_status` checks history without creating the ledger. Each [report](../crates/db/model/src/migration.rs) lists installed, newly applied and remaining names and versions. A status snapshot can become stale. Every subsequent run rechecks under its own lock.
- `migrate` applies the remaining versions. Repeating a completed migration run skips DDL and leaves the recorded rows untouched. `migrate_to` refuses backward targets. Append a new version to correct an applied migration.
- The [PostgreSQL implementation](../crates/db/src/postgres/migration.rs) holds a transaction-scoped advisory lock on one dedicated connection. It reads history in pages of 64 rows. Each version, name and exact SQL body is stored in `public.pack_migrations`. Use one manifest per database. Whitespace changes count as drift. Files should contain no secrets.
- PostgreSQL parses whole bound scripts via a temporary invoker-rights function on the migration connection. Keep each script and name within the driver's 8192-byte parameter limit. Use trusted, transactional PostgreSQL SQL only. Exclude client commands, explicit transaction boundaries and nontransactional operations. Sequence increments and external effects may survive rollback.
- An install error identifies the version. A failed rollback preserves the original error. On a commit error with an unknown outcome, inspect durable state before deciding what to do. The library never retries a migration automatically.

Both demos use a separate administrative command in the sandbox. Their HTTP services start with restricted roles. This local prototype requires tracked schemas and trusted local connections. Reversal requires an explicit script in the compiled manifest.

### Scheduling migration batches

Let your job runner choose when to start a batch. Pin the reviewed application binary, starting version and step count for that job. The count works like [Ecto's step option](https://hexdocs.pm/ecto_sql/Mix.Tasks.Ecto.Migrate.html). The required starting version prevents two workers with the same instructions from consuming consecutive batches.

For example, in the disposable Notes sandbox, with version 2 installed and five versions compiled, run `pack-notes --migrate --from 2 --step 1`. This installs version 3, leaving versions 4 and 5 pending. A second worker expecting version 2 stops. The next reviewed job can run `pack-notes --migrate --from 3 --step 2`. Dispatch accepts the same flags.

```rust
pub fn apply_batch<D: pack_db::Database>(
    db: &D,
    manifest: &[pack_db::Migration],
    from: usize,
    count: std::num::NonZeroUsize,
) -> pack_db::migration::MigrationResult<D::Error>
where
    D::Tx: pack_db::migration::MigrationSession,
{
    db.migrate_steps(manifest, from, count)
}
```

- Use `--from 0` for an empty history. The runner checks every installed version under the transaction lock, then compares the current version with `from`. A mismatch returns `MigrationError::UnexpectedVersion` before installing anything. Include this variant in exhaustive error matches.
- A positive step count caps the number of versions in one transaction. It can exceed the remaining count. An already current manifest with the expected starting version succeeds with zero applications. The step count does not bound runtime or guarantee that an intermediate schema can serve traffic.
- Like [Active Record's pending check](https://api.rubyonrails.org/classes/ActiveRecord/Migration.html#method-c-check_all_pending-21), `--check-migrations` lets a separate job require a current manifest. It never creates the ledger. Check the exit code before starting the service.

| Exit | Meaning |
| --- | --- |
| 0 | The requested batch succeeded, or the check found no pending migrations. A successful batch can leave work pending. |
| 1 | The start version changed, history diverged or the operation failed. Inspect `--migration-status` and the error before scheduling another job. |
| 2 | Invalid arguments, including zero steps or a missing starting version. |
| 4 | `--check-migrations` found pending versions in a valid manifest. |

`--migration-status` still succeeds when work is pending. Use [schema checks](#inspecting-a-live-schema) separately to detect changes outside the ledger. After an uncertain commit or a deliberate reversal, review the installed state and the job inputs. Never advance `--from` automatically on error.

### Authoring a migration

Use the application's own binary to draft a change. Generation and SQL preview work offline. Like [Ecto's generator](https://hexdocs.pm/ecto_sql/Mix.Tasks.Ecto.Gen.Migration.html) and [Rails migrations](https://guides.rubyonrails.org/active_record_migrations.html), the workflow starts with a named source file. Here the next version follows the compiled manifest so it fits the existing consecutive history check.

Try this from the root of a **scratch checkout**. The first command writes one file in the Notes source tree.

```sh
cargo run --locked --offline -p pack-notes -- --generate-migration examples/notes/src/migrations notes_by_created --index notes created_at id
```

1. Review `examples/notes/src/migrations/v0006.rs`. The index uses the supplied key order and the migration name. Its reverse drops just that index.
2. In [the Notes registry](../examples/notes/src/migrations.rs), change `db::migration_modules!(v0005);` to `db::migration_modules!(v0005, v0006);`. Only registered modules enter the manifest. Rebuild before generating another draft.
3. Inspect both directions. These commands rebuild automatically and print the exact SQL, including its original whitespace. Treat the output as sensitive if the migration contains literals.

```sh
cargo run --locked --offline -p pack-notes -- --migration-sql 6
cargo run --locked --offline -p pack-notes -- --migration-sql 6 --down
```

Run `--migration-status` and `--migrate` only inside your disposable database environment. Preview cannot verify live history, privileges or whether the referenced tables exist. Review any [snapshot](#inspecting-a-live-schema) changes before updating the expected schema. The checked-in showcase expects version 5.

- For a nullable column, try `--generate-migration examples/dispatch/src/migrations add_resolution --add-column tickets resolution text` with `pack-dispatch`. See `--help` for supported types. Column removal could discard data, so this template has no reverse step.
- For custom changes, omit the template flags. Fill in the empty change list before registration. An empty list fails schema validation. [Dispatch version 5](../examples/dispatch/src/migrations/v0005.rs) shows a custom index with an extension dependency.
- Use lowercase ASCII names, digits and underscores, up to 63 bytes, with a letter or underscore first. Choose a trusted existing directory. The generator creates the version file exclusively, even when two drafts have different names. If interrupted, inspect any partial file before continuing. Resolve competing versions in source control before applying either one. Preserve every installed version.

**Integrate with your own app.** Declare `mod migrations;` at the crate root, create `src/migrations/` and put `use pack_db as db;` and `db::migration_modules!();` in `src/migrations.rs`. Start with an empty vector or keep existing inline versions as [Notes](../examples/notes/src/schema.rs) does. Call `migrations::append_to(&mut changes)?` before passing the manifest to the command handler. A module that fails to build its schema leaves the vector unchanged.

```rust
pub fn migration_command(
    db: &pack_db::Postgres<'_>,
    changes: &[pack_db::Migration],
    args: &[String],
) -> u8 {
    // Only call from a trusted administrative entry point. Omit argv[0].
    pack_db::postgres::cli::run(db, changes, args)
}
```

For custom tooling, use [`postgres::cli::Draft`](../crates/db/src/postgres/cli.rs) to render source in memory, `write_new` to create the file and `preview` to inspect a compiled version. Keep HTTP request data out of the administrative command handler.

### Inspecting a live schema

Use `db.inspect_schema("public")` for a typed view of the tables that exist now, including databases without a migration ledger. [Active Record](https://api.rubyonrails.org/classes/ActiveRecord/ConnectionAdapters/SchemaStatements.html) offers similar inspection through its adapter. The [archive example](../crates/db/examples/migrations.rs) checks a composite foreign key and the timestamp default that PostgreSQL actually installed.

```rust
pub fn check_archive(
    db: &pack_db::Postgres<'_>,
    changes: &[pack_db::Migration],
) -> pack_db::postgres::catalog::CatalogResult<bool> {
    use pack_db::postgres::catalog::Generation;
    let snapshot = db.schema_snapshot("archive", changes)?;
    let Some(table) = snapshot.schema().table("publications") else {
        return Ok(false);
    };
    Ok(table.columns.iter().any(|column| {
        column.name == "recorded_at" && column.nullable
            && matches!(&column.generation, Generation::Default(sql) if sql == "CURRENT_TIMESTAMP")
    }))
}
```

Use `schema_snapshot` when you also need a checked migration version. It holds the migration lock, checks the complete installed history and reads the catalog on the same connection. It leaves a missing ledger absent. A mismatched history returns an error. A matching history can still hide a manual change. Use [`--schema-check` or `SchemaSnapshot::diff`](#checking-for-schema-drift) to locate structural differences.

Run `scripts/showcase notes` or `scripts/showcase dispatch`. Each app exposes `--schema-snapshot` on its administrative binary inside the isolated database sandbox. The harness compares the result with [Notes](../examples/notes/schema.jsonl) or [Dispatch](../examples/dispatch/schema.jsonl). To update a snapshot after an intentional change, capture stdout from that command on a freshly migrated disposable database, inspect the diff and check it in with the migration.

- **Format 1** uses JSON Lines. The header records the namespace and installed migration version. Tables sort by name, columns follow physical order, and constraints and indexes sort by name within each table. No application rows, object IDs or migration bodies are included. **Review expressions before sharing.** A default, constraint or index can contain sensitive literals.
- The [catalog API](../crates/db/src/postgres/catalog.rs) covers ordinary and partitioned tables and excludes the reserved `public.pack_migrations` table. It requires schema usage and table-level SELECT on every included table. An empty schema has no tables. A missing schema returns `MissingSchema`. One cursor reads up to 8,192 objects in pages of 64. Each JSON record is limited to 8,192 bytes and the full snapshot to 1 MiB. Failure returns no partial snapshot.
- Compare snapshots using the same PostgreSQL version and server settings. PostgreSQL [reconstructs expressions](https://www.postgresql.org/docs/16/functions-info.html) and can change their formatting across releases. Coordinate DDL outside the migration runner separately. The snapshot omits grants, policies, partition bounds, triggers, functions, sequences, views and other database objects. For a restorable SQL file, use the [structure export](#restoring-a-postgresql-structure).

### Checking for schema drift

A migration can be recorded correctly even after someone drops an index by hand. Use `--migration-status` to see the installed and pending versions. Use `--schema-check FILE` to compare the current public schema with a reviewed [snapshot](#inspecting-a-live-schema). The command checks migration history under the same lock as snapshot capture. It never runs pending migrations, changes a table or rewrites the reference file.

From the repository root, run `scripts/showcase notes` or `scripts/showcase dispatch` for a disposable demonstration. Inside their isolated environments, the administrative binaries accept either a local file or a stream of JSON Lines.

```sh
pack-notes --schema-check schema.jsonl
pack-dispatch --schema-check - < schema.jsonl
```

Use the matching application's snapshot. In the [Notes demonstration](../scripts/notes) the migration version stays at 5, but the revision index disappears. The command reports the missing object and exits with code 3.

```text
Schema drift at version 5.
Missing index "revisions_by_version" on "note_revisions"
```

| Exit | Meaning |
| --- | --- |
| 0 | The installed version and covered objects match. Pending migrations may still exist. |
| 1 | The check failed. Inspect the input, permissions, connection or migration history. |
| 2 | Invalid command arguments. |
| 3 | The observed version or structure differs. Review the reported changes before acting. |

The library also compares two captures offline. Pass the reviewed snapshot first.

```rust
pub fn compare_snapshots(
    reviewed: &str,
    observed: &str,
) -> Result<bool, pack_db::postgres::catalog::SnapshotError> {
    use pack_db::postgres::catalog::SchemaSnapshot;
    let expected = SchemaSnapshot::parse(reviewed)?;
    let actual = SchemaSnapshot::parse(observed)?;
    let report = expected.diff(&actual)?;
    for change in &report.differences {
        println!("{change}");
    }
    Ok(report.is_empty())
}
```

- Use unedited format-1 output, including the final newline. Parsing enforces the capture limits and canonical JSON encoding. Both snapshots must describe the same namespace. Offline comparison cannot authenticate the source or check the live migration ledger.
- The report compares partitioned table flags, columns and their physical order, constraints and indexes. A missing or unexpected table produces one finding. A renamed object appears as missing under its old name and unexpected under its new one. Version changes alone make `is_empty()` false.
- Reports include escaped object names. They omit definitions and defaults, which can contain sensitive literals. Inspect the original snapshots privately to review a changed definition. The same [catalog coverage limits](#inspecting-a-live-schema) apply. Never accept a new snapshot automatically after a mismatch.

### Restoring a PostgreSQL structure

Run `scripts/showcase notes` or `scripts/showcase dispatch` to try this in disposable PostgreSQL 16 containers. For PostgreSQL 17, prefix either command with `PACK_POSTGRES_VERSION=17`. The [shared test](../scripts/isolated-db) exports an older, populated database and restores it in a second cluster. It compares the versioned schemas, checks the application tables are empty, applies the next migration and writes as the service role.

The [pack_db API](../crates/db/src/postgres/dump.rs) keeps the migration lock while it checks the installed history and [exports a snapshot](https://www.postgresql.org/docs/16/functions-admin.html#FUNCTIONS-SNAPSHOT-SYNCHRONIZATION). Add a dedicated `--schema-export` branch to your administrative binary that calls `db.export_schema(&changes)` and exits successfully only on `Ok(())`. Reserve stdin and stdout for the [pack-db tool](../crates/db/tools/pack-db). The command waits for the tool to acknowledge the export. See [Notes](../examples/notes/src/schema.rs). For your own host integration, use `db.with_schema_dump(&changes, |source| ...)` and import `source.snapshot` before returning from the callback.

Like [Ecto](https://hexdocs.pm/ecto_sql/Mix.Tasks.Ecto.Dump.html) and [Active Record](https://guides.rubyonrails.org/active_record_migrations.html#schema-dumping-and-you), the tool uses [pg_dump](https://www.postgresql.org/docs/16/app-pgdump.html). The pinned Rattle compiler lacks `std::process::Command`, so a Python 3.8+ standard-library client starts the programs. Use Linux or macOS. In the showcases, the binaries and PostgreSQL utilities run inside the specified database container. File paths for SQL are on the host.

```sh
# The source container has the trusted app binary at /tmp/exporter.
tool=crates/db/tools/pack-db
"$tool" --container "$source_db" dump --app /tmp/exporter --output structure.sql

# Use a separate fresh cluster with an empty pack database and the service role.
"$tool" --container "$target_db" load --database pack --user postgres --input structure.sql
```

Without `--container`, provide a local binary and put `pg_dump` and `psql` on PATH in a private sandbox. Match the client tools to the server version. See [tested PostgreSQL versions](database-compatibility.md#postgresql-versions). Load uses loopback port 5432 unless you pass `--port`. Use simple ASCII names with letters, digits and underscores. These development commands assume isolated trust authentication.

For export, the host tools reconnect to `127.0.0.1` on the port supplied to `Postgres::new`, using the same database and user. A private proxy socket cannot be represented by that port. On a `via_mtls_proxy` client, `with_schema_dump` rejects the request with `DumpError::RequiresLoopback` before opening a connection or sharing a snapshot. The `--schema-export` command reports the error and exits with status 1.

- **Scope.** Dump uses one snapshot for the structure across schemas, installed extensions and any verified `public.pack_migrations` rows. Application rows and current sequence values stay behind. Object grants are included. Provision roles, role settings, database permissions and required extension software separately. Original ownership, tablespace assignments, publications and subscriptions are omitted.
- **Extensions.** Dump also uses `psql` to record installed extension names, schemas and versions (up to 1 MiB of JSON). PostgreSQL 16 can recreate an extension at the target server’s default version. If the installed set differs, load rolls back with `PDB02`. Replay the reviewed migrations on a fresh database to install pinned versions. Older exports lack this check. Regenerate them or verify versions separately.
- **Safety.** Only use a trusted application, source database and file. A [dump can execute arbitrary code](https://www.postgresql.org/docs/16/backup-dump.html) and contain sensitive literals, including exact migration bodies. Keep it private. Use a dedicated empty target with no other writers. Load checks for existing user schemas, common public objects and additional extensions. It never cleans a database.
- **Failure.** Dump creates a new owner-only file only after the app confirms success. [psql](https://www.postgresql.org/docs/16/app-psql.html) loads the structure in one transaction and stops on SQL errors. If the connection fails around commit, inspect the target before retrying. Verify `--schema-snapshot` against a reviewed baseline, then run `--migrate` for later versions. The lock coordinates pack_db migrations. Coordinate other DDL separately.

### Reverting migrations

Use `db.revert_to(&changes, target)` to keep versions 1 through `target`. The runner checks the entire installed history under the migration lock. It refuses to move forward or cross a version without an explicit inverse. A matching target does nothing. Target zero leaves the empty ledger in place if one exists.

Like [Ecto](https://hexdocs.pm/ecto_sql/Ecto.Migration.html#execute/2) and [Active Record](https://guides.rubyonrails.org/active_record_migrations.html), the manifest can pair each change with reviewed reverse operations. Provide them in execution order. For example, append an index to a manifest that already creates `books` in version 1.

```rust
pub fn title_index() -> Result<pack_db::Migration, pack_db::schema::SchemaError> {
    use pack_db::{schema::Change, Migration, PostgresSchema};
    Migration::reversible_schema(
        2,
        "title_index",
        PostgresSchema,
        &[Change::Index {
            name: "books_by_title",
            table: "books",
            columns: &["title"],
            unique: false,
            predicate: None,
        }],
        &[Change::DropIndex("books_by_title")],
    )
}
```

- For static SQL, use `Migration::new(version, name, up).with_down(down)`. Inspect `down_sql()` before deploying. A missing inverse makes that version irreversible. The ledger compares only the name and exact forward SQL for each version. Changing the reverse script **does not trigger drift detection**. Review it as privileged code with the same restrictions as the forward script.
- Reverting to version 1 runs the index drop and removes its matching history row in the same transaction. A multi-version revert runs newest first. If a step fails, the transaction rolls back earlier steps too. An unknown commit outcome requires a fresh status check. Keep the newer manifest available until the revert is confirmed.
- `report.reverted()` lists the removed versions in ascending manifest order. They appear in `pending()` again, so a later `migrate` reinstalls them. `applied()` is empty on a revert.
- A reverse script can destroy data. Dropping a column cannot restore its previous values. Leave unsafe versions irreversible. Even a [regular index drop](https://www.postgresql.org/docs/16/sql-dropindex.html) can block table access.

Run `scripts/showcase migrations` for a failed reversal and recovery across two versions. [Notes](../examples/notes/src/schema.rs) and [Dispatch](../examples/dispatch/src/schema.rs) each expose `--revert-to VERSION` for a removable index in their isolated showcases.

### Typed schema changes

Use `Migration::schema` for new versions. The [schema declarations](../crates/db/model/src/schema.rs) describe the changes. The [PostgreSQL renderer](../crates/db/src/postgres/schema.rs) produces the SQL without opening a connection. This example creates a table and an index in one version.

```rust
pub fn books() -> Result<pack_db::Migration, pack_db::schema::SchemaError> {
    use pack_db::schema::{Change, Index, Kind, Table, Text};
    use pack_db::{Migration, PostgresSchema};
    let table = Table::new("books")
        .add("id", Kind::Identity)
        .add("title", Text::new().printable(128))
        .add("state", Text::new().one_of(&["draft", "published"]).default_value("draft"));

    Migration::schema(1, "create_books", PostgresSchema, &[
        Change::CreateTable(table),
        Change::CreateIndex(Index::new("books_by_state", "books").key("state").key("id")),
    ])
}
```

Inspect the result with `books()?.sql()` or pass `&[books()?]` to the same database methods. Columns are required by default. Use `table.column(Column::new("author", Text::new()).nullable())` for an optional author. [Notes](../examples/notes/src/schema.rs) adds a timestamp to an existing table. [Dispatch](../examples/dispatch/src/schema.rs) uses references, a composite primary key and an ordered index.

- Steps run in declaration order. Local checks reject malformed identifiers, invalid defaults and references to a table created later in the same version. PostgreSQL checks the installed schema, reserved words and foreign key uniqueness. Choose lowercase unquoted identifiers. The default schema is `public`.
- Use `Change::Sql` only for trusted, complete statements such as grants. Keep their terminators. The final script, including newlines and escaped literals, must fit in 8192 bytes.
- Keep `Migration::new` for existing scripts. When converting a version, compare `migration.sql()` against the original bytes before applying. A change in whitespace counts as drift. The Notes and Dispatch showcases compare the stored scripts with their original SQL fixtures.

**Upgrading Rust callers.** `Migration` now owns its SQL. Use `migration.sql()` in place of field access. Borrow the manifest or clone an entry when reusing it. The type implements `Clone` and no longer implements `Copy`.

### Index methods and covering columns

Use `Change::CreateIndex` with [`schema::Index`](../crates/db/model/src/schema/index.rs). Start with the index name and table. Add keys in search order. Like [Ecto](https://hexdocs.pm/ecto_sql/Ecto.Migration.html#index/3) and [Active Record](https://api.rubyonrails.org/classes/ActiveRecord/ConnectionAdapters/SchemaStatements.html#method-i-add_index), the builder separates the lookup keys from extra columns stored for a read.

```rust
pub fn search_indexes() -> Result<pack_db::Migration, pack_db::schema::SchemaError> {
    use pack_db::schema::{Change, Index, IndexMethod};
    use pack_db::{Migration, Order, PostgresSchema};

    let queue = Index::new("parcels_by_stage", "parcels")
        .key("stage")
        .order_by("service_code", Order::DescNullsLast)
        .include(&["room_number"]);
    let search = Index::new("routes_search", "routes")
        .using(IndexMethod::Gin)
        .key("labels")
        .key("details");

    Migration::schema(4, "search_indexes", PostgresSchema, &[
        Change::CreateIndex(search),
        Change::CreateIndex(queue),
    ])
}
```

The queue index orders parcels within a stage and carries the room number for reads. Included columns do not participate in sorting or uniqueness. The GIN index supports containment searches on the labels array and the JSONB document. Run `scripts/showcase fields` to exercise the [queries](../crates/db/examples/fields.rs) and [inspect the installed indexes](../scripts/test-fields). PostgreSQL decides whether to use an index for a particular query.

| Method | Keys with built-in PostgreSQL 16 defaults | Included columns |
| --- | --- | --- |
| `BTree` (default) | All declared storage types. Supports explicit ordering and uniqueness. | Yes |
| `Hash` | One equality key | No |
| `Gin` | Arrays and JSONB | No |
| `Gist` | Ranges | Yes |
| `SpGist` | One text or range key | Yes |
| `Brin` | Declared types except boolean, JSONB and arrays | No |

- `.key("sku")` adds a column. Use `.key(IndexKey::Lower("sku"))` for the same case folding as [conflict targets](#upserts). Use `.predicate(IndexPredicate::IsNull("retired_at"))` to index only active rows. The predicate field can be separate from the keys.
- `.unique()` allows repeated NULLs by default. Add `.nulls_not_distinct()` to count NULLs as equal within an otherwise matching key on PostgreSQL 15+. For example, `.key("shop").key("code").unique().nulls_not_distinct()` permits one missing code per shop.
- Use at most 32 key and included columns together. The builder checks access method options and column types declared in the same version. PostgreSQL checks inherited types, existing data and object names at installation. Use the defaults above or specify an [operator class per key](#extensions-and-operator-classes). [Ordinary index builds](https://www.postgresql.org/docs/16/sql-createindex.html) can block writes. For a table in use, consider a [concurrent build](#concurrent-indexes).
- `Change::Index` and `Change::ExpressionIndex` retain their existing SQL. [Notes](../examples/notes/src/migrations/v0005.rs) and [Dispatch](../examples/dispatch/src/schema.rs) use the new builder with default ordering to preserve their installed versions. Adapters matching every `Change` variant must handle `CreateIndex`, `CreateExtension`, `CreateExtensionAt`, `UpdateExtension` and `DropExtension`.

### Concurrent indexes

Use a concurrent build when writers need to keep updating a table. [PostgreSQL](https://www.postgresql.org/docs/16/sql-createindex.html#SQL-CREATEINDEX-CONCURRENTLY) scans the table twice and can wait for existing transactions. Like concurrent builds in [Ecto](https://hexdocs.pm/ecto_sql/Ecto.Migration.html#index/3) and [Active Record](https://api.rubyonrails.org/classes/ActiveRecord/ConnectionAdapters/SchemaStatements.html#method-i-add_index), this operation runs outside a transaction block.

```rust
pub fn index_routes(db: &pack_db::Postgres<'_>) -> Result<(), pack_db::ConcurrentIndexError> {
    use pack_db::schema::Index;
    use std::time::Duration;

    let index = Index::new("routes_by_stage", "routes")
        .key("stages")
        .include(&["id"]);
    db.create_index_concurrently("public", &index, Duration::from_secs(30))
}
```

Call this once from a trusted administrative job. Finish any open transaction on the table first. The connection holds the same advisory lock as the migration runner across PostgreSQL's internal commits. The timeout applies separately to acquiring the lock and executing the command. Use whole milliseconds from 1 through 2,147,483,647. Pool checkout has its own wait budget.

Keep this operation out of migration scripts. It changes the live schema without recording a version. Review the [schema snapshot](#checking-for-schema-drift) after the operation and plan the same step for fresh installations. Reusing a name raises an error even if the existing index has the same definition.

If the build fails, check for an active build and inspect the table with `db.inspect_schema("public")`. Compare the index name, definition, uniqueness and validity. A failed build can leave an invalid index that still enforces uniqueness. A lost reply (`Driver(Error::UnknownOutcome)`) can also mean the operation succeeded. Never retry or remove an index based on the error alone.

After confirming ownership and dependencies, use `db.drop_index_concurrently("public", "routes_by_stage", timeout)` to remove one reviewed index. [Concurrent removal](https://www.postgresql.org/docs/16/sql-dropindex.html) uses `RESTRICT` and cannot remove an index backing a constraint. PostgreSQL disallows both operations on a partitioned parent.

Run `scripts/showcase fields` to see [two writers and a failed unique build](../crates/db/examples/fields.rs). [Independent SQL](../scripts/test-fields) checks the replacement index and the unchanged ledger.

### Extensions and operator classes

[Dispatch](../examples/dispatch/src/migrations/v0005.rs) already searches ticket titles with a bound `ILIKE` pattern. Version 5 gives PostgreSQL the option to use a [trigram index](https://www.postgresql.org/docs/16/pgtrgm.html) even when the pattern starts with `%`. Short or common terms can still favor a different plan. Check [the query plan](https://www.postgresql.org/docs/16/using-explain.html) with representative data.

```rust
pub fn title_search() -> Result<pack_db::Migration, pack_db::schema::SchemaError> {
    use pack_db::schema::{Change, Index, IndexMethod, OperatorClass};
    use pack_db::{Migration, PostgresSchema};

    let titles = Index::new("tickets_by_title", "tickets")
        .using(IndexMethod::Gin)
        .key(OperatorClass::GinTrgm("public").on("title"));
    Migration::reversible_schema(
        5, "tickets_by_title", PostgresSchema,
        &[Change::CreateExtension("pg_trgm"), Change::CreateIndex(titles)],
        &[Change::DropIndex("tickets_by_title"), Change::DropExtension("pg_trgm")],
    )
}
```

- Call `db.extension_status("pg_trgm")?` to inspect `pack_db::postgres::catalog::ExtensionStatus`. An extension can be unavailable, available on the server, or installed in this database. Installed status includes the schema and installed version. The server default version can be absent. Check the schema before choosing the operator class.
- [Creating an extension](https://www.postgresql.org/docs/16/sql-createextension.html) runs server-provided code. Use reviewed extensions and a target schema where only trusted roles can create objects. The administrator must supply the extension files and installation privileges. `CreateExtension` uses the server default version and installs objects in the migration schema. Use a static identifier such as `pg_trgm` or hyphenated components such as `uuid-ossp`.
- Extensions are database-wide. The example assumes exclusive ownership and fails if `pg_trgm` is already installed. For a shared installation, provision it separately and include only the index steps in both directions. [Dropping an extension](https://www.postgresql.org/docs/16/sql-dropextension.html) uses `RESTRICT`. A second dependent index aborts the reversal and preserves the first index and migration history.
- Apply a class to one key using `.on(...)`. Use `GinTrgm(schema)` or `GistTrgm(schema)` for text, `TextPattern` for B-tree text patterns, or `JsonbPath` for [GIN containment and JSON path searches](https://www.postgresql.org/docs/16/datatype-json.html#JSON-INDEXING). Keep the default JSONB class when you need key existence. `OperatorClass::Named { schema, name }` quotes each identifier separately and leaves method and type checks to PostgreSQL.

### Pinning and updating an extension

Use `CreateExtensionAt` for a specific version on a fresh database. For an existing installation, append a separate `UpdateExtension` step. Leave every applied migration unchanged. The extension belongs to the whole database, so coordinate updates with every application using it.

```rust
pub fn search_versions() -> Result<Vec<pack_db::Migration>, pack_db::schema::SchemaError> {
    use pack_db::schema::Change;
    use pack_db::{Migration, PostgresSchema};

    let name = "pg_trgm";
    Ok(vec![
        Migration::schema(1, "search", PostgresSchema, &[
            Change::CreateExtensionAt { name, version: "1.5" },
        ])?,
        Migration::schema(2, "upgrade_search", PostgresSchema, &[
            Change::UpdateExtension { name, to: "1.6" },
        ])?,
    ])
}
```

- `db.extension_versions("pg_trgm")?` lists [server-supplied versions](https://www.postgresql.org/docs/16/view-pg-available-extension-versions.html) with `version` and `installed` fields in byte order. An empty list means no available files. More than 64 rows returns `Error::TooManyRows`. Use `extension_status` to check the installed label even if the server files are gone.
- PostgreSQL chooses the [update path](https://www.postgresql.org/docs/16/extend-extensions.html#EXTEND-EXTENSIONS-UPDATES) from installed scripts. A listed version can lack a path from the current one. Review the target and intermediate scripts before running [ALTER EXTENSION](https://www.postgresql.org/docs/16/sql-alterextension.html). Labels have no implied ordering. No downgrade is generated.
- A pin controls installation. Repeating an applied migration checks the ledger. Check the live version separately after administrative changes. [Structure restores](#restoring-a-postgresql-structure) check against the source database at export time.
- Run `scripts/showcase lending` to see [Lending](../crates/db/examples/lending.rs) build a title index on 1.5. An unavailable target after the 1.6 update rolls the batch back to 1.5. The example then applies just the reviewed update. [Independent SQL](../scripts/test-lending) checks the version, index and matching book.

### Named checks, unique keys and exclusions

For a single studio, two active reservations may touch at an endpoint but cannot share time. A cancelled reservation keeps its reference and releases its time. Each database rule has a stable name you can reuse when [mapping write errors](#casting-and-database-errors).

```rust
pub fn studio_schema() -> Result<pack_db::Migration, pack_db::schema::SchemaError> {
    use pack_db::schema::{
        Change, Check, CheckExpr, Column, Deferrable, Exclude, Exclusion,
        ExclusionMethod, IndexPredicate, Kind, RangeType, Table, Text, Unique,
    };
    use pack_db::{Migration, PostgresSchema};

    let studio = Table::new("reservations")
        .add("id", Kind::Identity)
        .add("reference", Text::new())
        .add("during", Kind::Range(RangeType::Timestamp))
        .column(Column::new("cancelled_at", Kind::Timestamp { default_now: false }).nullable());
    let active = Exclusion::new(
        "active_time", "reservations", ExclusionMethod::Gist,
        &[Exclude::Overlaps("during")],
    )
    .predicate(IndexPredicate::IsNull("cancelled_at"))
    .deferrable(Deferrable::InitiallyDeferred);

    Migration::schema(1, "studio", PostgresSchema, &[
        Change::CreateTable(studio),
        Change::AddUnique(Unique::new("reference_key", "reservations", &["reference"])),
        Change::AddCheck(Check::new(
            "nonempty_time", "reservations", CheckExpr::NonEmptyRange("during"),
        )),
        Change::AddExclusion(active),
    ])
}
```

Use half-open intervals such as `[12:00, 13:00)` and `[13:00, 14:00)`. To swap them, update both reservations in one transaction. Match each ID and its previous interval. Return an error on a missing match so the first edit rolls back if the second row changed. Check the result of the transaction before reporting success. A conflict left at commit returns `TransactionError::Commit` even if both updates returned records.

| Rule | Behavior |
| --- | --- |
| `Check` | Compare columns or compare a column with an integer or text literal. Also supports `IsNotNull` and `NonEmptyRange`. A SQL comparison with NULL can pass a check. Require a value separately. Use `not_valid()` and a later `ValidateConstraint` to [stage validation](#adding-a-foreign-key-to-existing-rows). |
| `Unique` | Use one column or a list. NULLs are distinct by default. On PostgreSQL 15 or later, `nulls_not_distinct()` makes repeated missing values conflict within the same key. |
| `Exclusion` | Reject a pair of rows when every listed comparison is true. Use B-tree equality or GiST range overlap. A predicate can limit the rule to rows with a NULL or non-NULL field. PostgreSQL checks operator classes. Scalar equality in GiST may require an extension. |

Unique and exclusion constraints own their indexes. Use `DropConstraint` to remove them. Renaming their index also renames the constraint. Both are non-deferrable by default. Keep a non-deferrable unique key for [upserts](#upserts). [PostgreSQL](https://www.postgresql.org/docs/16/sql-createtable.html) cannot use a deferrable constraint as a conflict arbiter. Checks always apply immediately.

Run `scripts/showcase constraints` for the [booking example](../crates/db/examples/constraints.rs). It starts with immediate rules so conflicts map to fields, then changes the timing in a new migration and swaps two reservations. [Independent SQL](../scripts/test-constraints) checks each reservation ID and interval.

### Adding a foreign key to existing rows

A poster can belong to a set list or be unassigned. Version 1 created `set_lists` with a primary key on `(org, number)` and a `posters` table with two nullable columns, `org` and `list`. Each pair below maps a child column to its parent. A renumbered set list moves its posters with it. Removing a list keeps the posters and clears both key columns.

```rust
pub fn poster_versions() -> Result<[pack_db::Migration; 2], pack_db::schema::SchemaError> {
    use pack_db::schema::{Change, ForeignKey, ForeignKeyAction};
    use pack_db::{Migration, PostgresSchema};

    let owner = ForeignKey::new(
        "poster_owner", "posters", "set_lists",
        &[("org", "org"), ("list", "number")],
    )
    .match_full()
    .on_update(ForeignKeyAction::Cascade)
    .on_delete(ForeignKeyAction::SetNull)
    .not_valid();

    Ok([
        Migration::schema(2, "protect_posters", PostgresSchema, &[
            Change::AddForeignKey(owner),
        ])?,
        Migration::schema(3, "validate_posters", PostgresSchema, &[
            Change::ValidateConstraint("posters", "poster_owner"),
        ])?,
    ])
}
```

1. Append both versions to the manifest. Run `db.migrate_to(&changes, 2)` to commit protection for new writes. `not_valid()` skips the initial scan of old rows. Running both versions in one call would put them in the same transaction.
2. Review old data and repair incomplete or missing links. With `match_full()`, either both columns must be NULL or the pair must identify a parent. Use the default simple match for a song that retains its organization when unlinked. Avoid clearing a column that also controls access.
3. Run `db.migrate(&changes)`. If validation fails, version 2 remains in force. Correct the data and retry version 3. Check `migration_status` after an uncertain commit. Both stages still take [PostgreSQL locks](https://www.postgresql.org/docs/16/sql-altertable.html).

**Checking new writes at commit** is a separate choice. The [set list example](../crates/db/examples/nested.rs) uses `.deferrable(Deferrable::InitiallyDeferred)` for songs. A statement can return an updated record and the transaction can still fail with `TransactionError::Commit`. Publish results only after a confirmed commit. The default key checks immediately and cannot be deferred. `InitiallyImmediate` allows explicit deferral in a transaction.

- `on_update` and `on_delete` default to `NoAction`. Other options are `Restrict`, `Cascade`, `SetNull` and `SetDefault`. Actions affect the whole key. A delete cascade removes dependent rows. Of these parent-side actions, only the `NoAction` check can be deferred in [PostgreSQL](https://www.postgresql.org/docs/16/sql-createtable.html). `Restrict` always checks immediately.
- Use a stable name for mapping database errors. `Change::DropConstraint("posters", "poster_owner")` removes the constraint with `RESTRICT`. Replace it in the same migration when changing the policy. Leave installed versions untouched.
- Both tables use the same schema prefix. Preflight checks known column types for equality, treating numeric precisions as the same storage family. PostgreSQL checks the live schema and the parent key's uniqueness. Index the child columns separately when needed.

Run `scripts/showcase nested` to see a partial pair rejected, an old poster repaired and a song move rolled back at commit.

### Typed column defaults

Set a database default on the column when all writers should get the same value on omission. The [fields example](../crates/db/examples/fields.rs) upgrades a populated table and starts two routes. One accepts every default with `RouteSetup::insert()?.default_values()?`. The other uses `set_null(RouteSetup::preferences()?)` to opt out.

```rust
pub fn route_defaults() -> Result<pack_db::Migration, pack_db::schema::SchemaError> {
    use pack_db::schema::{AlterColumn, ArrayType, Change, Column, DefaultValue, Kind};
    use pack_db::{Migration, PostgresSchema};

    let reminders = Column::new("reminder_minutes", Kind::Array(ArrayType::BigInt))
        .default_value(DefaultValue::BigIntArray(&[60, 15]));
    let preferences = Column::new("preferences", Kind::Jsonb).nullable()
        .default_value(DefaultValue::Jsonb("{}"));
    Migration::schema(5, "route_defaults", PostgresSchema, &[
        Change::AddColumn("routes", reminders),
        Change::AddColumn("routes", preferences),
        Change::AlterColumn("routes", "preferences",
            AlterColumn::SetDefault(DefaultValue::Jsonb(r#"{"copy":"driver's"}"#))),
        Change::AlterColumn("routes", "labels",
            AlterColumn::SetDefault(DefaultValue::EmptyArray(ArrayType::Text))),
        Change::AlterColumn("routes", "stages",
            AlterColumn::SetDefault(DefaultValue::TextArray(&["owner's hold"]))),
    ])
}
```

[PostgreSQL](https://www.postgresql.org/docs/16/ddl-alter.html) gives existing routes the initial reminders and `{}` for the new preferences column. Changing the default afterward leaves those preferences in place. Future inserts that omit preferences get `{"copy":"driver's"}`. SQL NULL and JSON `null` are distinct.

- For a new table pass the same column to `Table::column`. Use one default per column. A kind that already supplies a default or identity generator rejects another.
- `EmptyArray` accepts any supported element type. `TextArray` and `BigIntArray` accept one-dimensional lists of present values. The same size and encoding checks as `PgArray` and `Jsonb` apply. PostgreSQL checks types inherited from earlier versions. Your application still needs to validate custom enums and embedded record shapes.
- Migration SQL is recorded in history. Use static values suitable for disclosure and append a version to change a default. Existing builders retain their SQL. If constructing `schema::Column` with a struct literal, add `default: None` or use `Column::new`. Custom renderers matching `DefaultValue` must handle the new variants and the column default.

### Changing an existing schema

Append a version and use the new names as soon as each rename takes effect. Suppose version 1 created `items` with an index `items_by_name`, a populated `name` column, an integer `cost` with a default, and an obsolete `legacy_code`. After checking that every name is present, costs fit the new precision and the old codes can be discarded, install this as version 2.

```rust
pub mod evolution {
    use pack_db::schema::{AlterColumn, Change, ColumnType, DefaultValue, SchemaError};
    use pack_db::{Migration, PostgresSchema};

    pub fn upgrade() -> Result<Migration, SchemaError> {
        let money = ColumnType::FixedDecimal { precision: 10, scale: 2 };
        Migration::schema(2, "publish_offers", PostgresSchema, &[
            Change::RenameTable { from: "items", to: "offers" },
            Change::RenameColumn { table: "offers", from: "name", to: "title" },
            Change::RenameIndex { from: "items_by_name", to: "offers_by_title" },
            Change::AlterColumn("offers", "cost", AlterColumn::DropDefault),
            Change::AlterColumn("offers", "cost", AlterColumn::Type(money)),
            Change::AlterColumn("offers", "cost",
                AlterColumn::SetDefault(DefaultValue::Decimal("12.50"))),
            Change::AlterColumn("offers", "title", AlterColumn::SetNotNull),
            Change::DropColumn("offers", "legacy_code"),
        ])
    }
}
```

- An existing cost of 7 becomes 7.00. A new offer that omits cost gets 12.50. A default leaves existing NULLs alone. Plan an explicit backfill before `SetNotNull` if any are present. [Dispatch](../examples/dispatch/src/schema.rs) preserves unknown event times and sets a default for future events.
- `Type` changes storage using PostgreSQL's assignment cast. It adds no checks such as a ban on numeric NaN. Review existing defaults and constraints separately. A custom `USING` clause requires trusted SQL. [ALTER TABLE](https://www.postgresql.org/docs/16/sql-altertable.html) can take an exclusive lock, scan or rewrite a table.
- `DropColumn`, `DropIndex` and `DropTable` use `RESTRICT`. External dependencies can block a drop. A successful drop can still destroy data and local indexes. Plan recovery before committing. Declare [explicit reverse steps](#reverting-migrations) only when the previous state can be recovered.
- Validation follows typed declarations in this version. PostgreSQL checks prior schema, data and dependencies. Update exhaustive matches on `Change` and `SchemaError` for the new schema operations, including `AddCheck`, `AddUnique`, `AddExclusion` and the `InvalidConstraint` error.

Run `scripts/showcase migrations` to watch the [archive upgrade](../crates/db/examples/migrations.rs) reject a required timestamp, restore the old table and retry the unrecorded version with a nullable timestamp.

### Schema prefixes

A schema prefix lets two tables share the same name and IDs. Declare the prefix on both the model and its migration. The model fixes the table used by reads, inserts, updates and associations. The migration renderer qualifies typed tables, added columns, index targets and foreign key targets in that version.

```rust
pub mod archive {
    use pack_db::{model, Id, Migration, PostgresSchema, Text};
    use pack_db::schema::{Change, Kind, SchemaError, Table, Text as SqlText};

    model! {
        pub struct ArchivedBook("archive", "books") {
            #[generated]
            pub id: Id,
            pub title: Text(128),
        }
    }

    pub fn create() -> Result<Migration, SchemaError> {
        let books = Table::new("books")
            .add("id", Kind::Identity)
            .add("title", SqlText::new().printable(128));
        Migration::schema(1, "archive", PostgresSchema::in_schema("archive"), &[
            Change::Sql("CREATE SCHEMA archive;"),
            Change::CreateTable(books),
        ])
    }
}
```

This example starts a fresh manifest. In an existing database, append the next version to the shared manifest. `public.pack_migrations` records all versions, including ones for other schemas. Changing the prefix of an installed version changes its SQL and triggers drift detection.

Supply one static schema name. Use separate table and schema arguments, since `"archive.books"` is rejected as a single identifier. The default `PostgresSchema` keeps the original `public` SQL. The renderer leaves trusted `Change::Sql` fragments untouched and keeps the connection's `search_path` unchanged. Configure privileges separately for each role.

Run `scripts/showcase migrations` for the [two-schema example](../crates/db/examples/migrations.rs). A book exists in both schemas with ID 1. A second book exists only in `public`. An archive edition can reference the first book. A scoped insert for the second returns `None`.

## Adding a driver

1. Keep transport code independent of the model. Connect it through a driver module in `pack_db`. Implement [Database and Session](../crates/db/model/src/database.rs). Use [the PostgreSQL adapter](../crates/db/src/postgres.rs) as a reference. Keep application tables and model types in the consumer.
2. Choose numbered placeholders with `Dialect`. The SELECT renderer supports PostgreSQL `$1` and SQLite `?1` syntax. PostgreSQL is the only implemented driver. The SQLite test double checks placeholder choice. A real driver must also handle native type conversion, schema names, transactions, cancellation and errors.
3. Translate the ordered text bindings to the driver's parameters. Return text columns in projection order with SQL NULL represented by `None`. Honor the requested cap and reject excess rows. Make the adapter's standalone SELECT read-only. Application-authored SQL, including write statements, may be database specific.
4. Implement transaction reads and writes on one session. Driver authors upgrading from a custom `Session::all` implementation now supply `Session::dialect` and `Session::select`. The default read methods use those hooks to run trusted generated SELECTs. Enforce the supplied result cap in the driver. Keep `Session::query` for trusted static statements. The optional [WriteSession](../crates/db/model/src/write.rs) currently receives PostgreSQL statements. [BulkSession](../crates/db/model/src/write/bulk.rs) adds count-only execution and requires the server's actual affected count. [ReturningSession](../crates/db/model/src/write/returning.rs) supports bounded returned rows and requires aborting on excess rows. Add dialect-specific write rendering before enabling these capabilities on another backend. Close or discard unfinished sessions on drop. Distinguish an unconfirmed commit from a confirmed rejection and never silently repeat an operation.
5. Implement `LockingSession` only if the driver can preserve [row locks](#row-locks) through a transaction. Define the supported modes in the associated `Lock` type. For [explicit isolation](#transaction-isolation), implement `TransactionIsolation` with a driver-specific `Level` type. Implement the optional `SavepointSession` for nested work only if the driver supports independent rollback and release. The [shared callback lifecycle](../crates/db/src/savepoint.rs) prevents commit after incomplete cleanup. PostgreSQL shadows earlier marks with the same name. Confirm naming behavior for each backend. Override `Session::commit_rejected` only for definitive rejection. Its default suppresses both pending [callback](#transaction-callbacks) queues after any commit error.
6. For typed DDL, implement `SchemaDialect` over validated changes, with stable rendering and tests for escaping. Optionally implement [MigrationSession](../crates/db/model/src/migration.rs) on the transaction. Lock before reading history and preserve the exact script identity. All writes must participate in that transaction. Drivers without this capability can still implement Database. Implement `ReversibleMigrationSession` only if the driver can execute an inverse and remove the matching ledger row atomically.
7. Exercise the [portable tests](../crates/db/model/src/database.rs), [association examples](../crates/db/model/examples/associations.rs) and a real two-session test like the [PostgreSQL example](../crates/db/examples/transaction.rs). Include NULL, empty fields, invalid rows, conflicting writes and rollback errors.

## Further work

See the [compatibility guide](database-compatibility.md) for current limits and tested PostgreSQL versions, and the [checklist](database-roadmap.md) for release work.

For proof boundaries, distinguish local validation and message construction from PostgreSQL's execution, durability and the external peer's behavior. Test the latter with real operations. Unmapped database failures return a generic response. No SQL, request bodies or driver errors should enter application logs.
