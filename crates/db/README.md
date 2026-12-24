# pack_db

One database dependency for Rattle applications. Define a schema, validate input, query typed records and run transactions against PostgreSQL 16 or 17. Use the local driver only with disposable data on isolated loopback.

[Compare the API with Ecto and Active Record](../../docs/database-compatibility.md) or check [PostgreSQL version coverage](../../docs/database-compatibility.md#postgresql-versions).

## Add it to an application

Save the [schema example](#try-a-schema) as `src/main.rs` in a new application. Both routes below print SQL beginning with `CREATE TABLE public.books (` without connecting to PostgreSQL.

### Native Rattle

With a [built Rattle checkout](../../docs/verification.md#separate-crates) and `rattle-pack` next to your application, copy the [module configuration](../../README.md#use-a-package) into `MODULE.bazel`. Create `BUILD.bazel` alongside it.

```starlark
load("@rattle//bazel:rules.bzl", "rattle_binary")

rattle_binary(
    name = "database",
    crate_edition = "2021",
    deps = [
        "@rattle_pack//crates/db:pack_db",
        "@rattle//library/std",
    ],
)
```

Run `bazel run //:database` from your application directory.

### Cargo compatibility

In a new Cargo binary project next to `rattle-pack`, add `pack_db` to the existing dependencies table in `Cargo.toml`.

```toml
[dependencies]
pack_db = { path = "../rattle-pack/crates/db" }
```

Without a local checkout, set `REV` to the full Git commit of the guide you're following and use the command below. The `v0.5.0` tag predates `pack_db`, even though the manifest still says `0.5.0`. If you're upgrading, see [the import changes](#moving-from-separate-database-packages).

```sh
cargo add pack_db --git https://github.com/jrusso1020/rattle-pack.git --rev "$REV"
```

Run `cargo run --offline`. Cargo resolves the model and PostgreSQL wire crates through `pack_db`. [Notes](../../examples/notes/Cargo.toml) adds only HTTP. [Dispatch](../../examples/dispatch/Cargo.toml) also uses streaming frames and structured logging.

## Try a schema

The migration describes how to install a table. The model describes the fields this application reads. This program checks the generated reads and writes and prints the migration without opening a connection.

```rust
use pack_db::schema::{self, Change, Kind, Table};
use pack_db::{cast, model, Id, Insert, LikePattern, Migration, PageLimit, PostgresSchema, Text};

model! {
    pub struct Book("books") {
        #[generated]
        pub id: Id,
        pub title: Text(128),
    }
}

fn main() {
    let mut query = Book::select(PageLimit::new(10).unwrap()).unwrap();
    query.eq(&Book::id().unwrap(), &Id::new(7).unwrap()).unwrap();
    let term = Text::parse(b"50%", 128).unwrap();
    let title = Book::title().unwrap();
    let discounted = title.ilike(LikePattern::Contains(&term)).unwrap();
    let free = title.eq(&Text::parse(b"Free", 128).unwrap());
    query.filter(discounted.or(free).unwrap()).unwrap();
    assert_eq!(query.bind_values(), [
        b"7".to_vec(), b"%50!%%".to_vec(), b"Free".to_vec(), b"10".to_vec()
    ]);

    let input = [("title", "Ada's book")];
    let title = cast!(Book { title }, &input => title).unwrap();
    let insert = Book::insert().unwrap()
        .set(Book::title().unwrap(), &title).unwrap()
        .statement().unwrap();
    assert_eq!(insert.bindings(), [Some(b"Ada's book".to_vec())]);

    let row = || Book::insert().unwrap().set(Book::title().unwrap(), &title).unwrap();
    let batch = Insert::batch(vec![row(), row()]).unwrap();
    assert_eq!(batch.len(), 1);
    assert!(batch[0].sql().ends_with("VALUES ($1), ($2)"));

    let books = Table::new("books")
        .add("id", Kind::Identity)
        .add("title", schema::Text::new().printable(128));
    let changes = [Change::CreateTable(books)];
    let create = Migration::schema(1, "create_books", PostgresSchema, &changes).unwrap();
    print!("{}", create.sql());
}
```

From the Rattle Pack root, run `cargo run --offline -p pack_db --example models` for a [complete model](examples/models.rs). It declares an author’s books with `associations!`, binds the author on insert and checks availability on update. Read about [model types](../../docs/database.md#typed-models), [reusable filters](../../docs/database.md#grouped-filters) and [text patterns](../../docs/database.md#text-search).

Run `scripts/test-migrations` from the repository root to [install, upgrade and recover](examples/migrations.rs) on a private database. Read the [migration guide](../../docs/database.md#schema-migrations) for ordering, locks, validation and rollback. Keep the migration role separate from the serving role.

| I want to | Start with | Example |
| --- | --- | --- |
| Cast writable inputs | `cast!`, `Params`, `Column::cast` | [Dispatch input](../../examples/dispatch/src/input.rs) |
| Validate a field and translate errors | `#[validate(...)]`, `FieldCode::key` | [Loan form](examples/models.rs) |
| [Build ordered and covering indexes](../../docs/database.md#index-methods-and-covering-columns) | `schema::Index`, `schema::IndexMethod`, `Order` | [Parcel queue and route search](examples/fields.rs) |
| [Pin and upgrade an extension](../../docs/database.md#pinning-and-updating-an-extension) | `CreateExtensionAt`, `UpdateExtension`, `Postgres::extension_versions` | [Book title search](examples/lending.rs) |
| [Install extensions and specify operator classes](../../docs/database.md#extensions-and-operator-classes) | `schema::Change`, `schema::OperatorClass`, `Postgres::extension_status` | [Dispatch title search](../../examples/dispatch/src/schema.rs) |
| [Name and enforce database rules](../../docs/database.md#named-checks-unique-keys-and-exclusions) | `schema::Check`, `schema::Unique`, `schema::Exclusion` | [Studio swaps](examples/constraints.rs) |
| Map constraint errors | `constraint`, `ConstraintKind`, `WriteError::Field` | [Room bookings](examples/constraints.rs) |
| Validate and decode a record | `model!`, `Id`, `Text`, `Model` | [Notes](../../examples/notes/src/model.rs) |
| Scope reads and writes to a tenant | `model!` with `keys`, `associations!`, `insert_with_key` | [Named and composite keys](../../docs/database.md#named-and-composite-keys) |
| Generate UUID keys and link child records | `Uuid`, `schema::Uuid`, `associations!` | [Editions and copies](../../docs/database.md#uuid-keys-and-relationships) |
| Store exact rates or amounts | `Decimal`, `validate::decimal`, `schema::Kind::FixedDecimal` | [Decimal fields and numeric equality](../../docs/database.md#exact-decimals) |
| Use a named PostgreSQL schema | `PostgresSchema::in_schema`, `model!` | [Archive example](../../docs/database.md#schema-prefixes) |
| [Draft a typed migration and preview SQL](../../docs/database.md#authoring-a-migration) | `postgres::cli::Draft`, `migration_modules!`, `postgres::cli::run` | [Notes registry](../../examples/notes/src/migrations.rs) and [Dispatch index](../../examples/dispatch/src/migrations/v0005.rs) |
| [Revert installed versions](../../docs/database.md#reverting-migrations) | `Migration::reversible_schema`, `Migration::with_down`, `Database::revert_to` | [Index rollback and recovery](examples/migrations.rs) |
| [Check schema drift](../../docs/database.md#checking-for-schema-drift) | `SchemaSnapshot::parse`, `SchemaSnapshot::diff`, `--schema-check` | [Missing revision index](../../scripts/notes) and [unexpected search index](../../scripts/dispatch) |
| [Inspect a live schema](../../docs/database.md#inspecting-a-live-schema) | `Postgres::inspect_schema`, `Postgres::schema_snapshot` | [Archive metadata](examples/migrations.rs) and [Notes snapshot](../../examples/notes/schema.jsonl) |
| [Restore a PostgreSQL structure](../../docs/database.md#restoring-a-postgresql-structure) | `Postgres::with_schema_dump`, `Postgres::export_schema` | [pack-db](tools/pack-db) and [both showcases](../../scripts/isolated-db) |
| Add a column | `schema::Change::AddColumn` | [Notes migrations](../../examples/notes/src/schema.rs) |
| [Rename, alter or drop schema objects](../../docs/database.md#changing-an-existing-schema) | `schema::Change`, `schema::AlterColumn`, `schema::ColumnType`, `schema::DefaultValue` | [Archive upgrade](examples/migrations.rs) |
| [Protect existing associations](../../docs/database.md#adding-a-foreign-key-to-existing-rows) | `schema::ForeignKey`, `schema::ForeignKeyAction`, `schema::Deferrable` | [Set lists and posters](examples/nested.rs) |
| Define references, indexes and composite keys | `schema::Table`, `schema::BigInt`, `schema::Change` | [Dispatch migrations](../../examples/dispatch/src/schema.rs) |
| Validate a document with nested records | `embed!`, `Embedded`, `cast_embed` | [Delivery stops and virtual fields](../../docs/database.md#embedded-records-and-virtual-fields) |
| Change individual items in a stored list | `edit_list`, `edit_items`, `set_embed` | [Editing by ID](../../docs/database.md#editing-an-embedded-list-by-id) |
| Store and query JSON documents | `Jsonb`, `Kind::Jsonb`, `path_eq` | [Shipment instructions](../../docs/database.md#jsonb-documents) |
| Query typed arrays and preserve indexes | `PgArray`, `schema::ArrayType`, `overlaps` | [Array guide](../../docs/database.md#postgresql-arrays) |
| Map variants to labels or integer codes | `db_enum!`, `LABELS`, `CODES` | [Mapped enums](../../docs/database.md#mapped-enums) |
| Define an application field | `CustomField`, `CastValue`, `BindValue` | [Custom fields](../../docs/database.md#custom-fields) |
| Store a small binary value | `Binary`, `Kind::Binary` | [Book covers](../../docs/database.md#binary-fields) |
| Prevent overlapping bookings | `PgRange`, `RangeType`, `contains_value`, `overlaps` | [Ranges and reservations](../../docs/database.md#postgresql-ranges) |
| Preserve a local schedule across time zones | `Date`, `Time`, `LocalTimestamp` | [Room hours](../../docs/database.md#calendar-dates-and-local-times) |
| Track creation and modification times | `Table::timestamps`, `#[updated_at]` | [Automatic timestamps](../../docs/database.md#automatic-timestamps) |
| Protect database defaults and creation-only fields | `#[generated]`, `#[insert_only]`, `default_values` | [Field write rules](../../docs/database.md#generated-and-insert-only-fields) |
| Create or edit a record | `Book::insert`, `Book::update`, `Database` | [Standalone writes](examples/migrations.rs) |
| Resume a scan or divide a job between workers | `page_by`, `batches`, `batches_in`, `next_batch` | [Composite cursors](../../docs/database.md#composite-cursors-and-worker-ranges) and [nullable and text keys](../../docs/database.md#nullable-and-text-cursors) |
| Limit simultaneous workers and waiting callers | `postgres::PoolOptions`, `Postgres::with_pool_options`, `pool_stats` | [Connection pooling](../../docs/database.md#connection-pooling) |
| Interrupt a read or write | `Postgres::with_cancel_listener`, `PgTransaction::cancel_token`, `CancelToken::cancel_query` | [Cancellation and rollback](../../docs/database.md#canceling-a-running-operation) |
| Set a deadline on a statement | `PgTransaction::set_statement_timeout` | [Worker recovery](../../docs/database.md#statement-timeouts) |
| [Reuse SQL across pooled transactions](../../docs/database.md#reusing-statements-across-transactions) | `Postgres::with_pooled_statement_cache` | [Stock counts and timing comparison](examples/bulk.rs) |
| [Reuse generated SQL in one transaction](../../docs/database.md#reusing-prepared-statements) | `Postgres::with_statement_cache` | [Inventory import](examples/bulk.rs) |
| Count and time calls without SQL or values | `Postgres::with_query_log`, `postgres::QueryLog` | [Query events](../../docs/database.md#counting-and-timing-queries) |
| Inspect a plan without running the read | `db.explain`, `tx.explain`, `QueryPlan` | [PostgreSQL 16+ plans](../../docs/database.md#inspecting-a-query-plan) |
| Stream a filtered result inside a transaction | `StreamingSession`, `stream_all`, `stream_fields` | [Streaming](../../docs/database.md#streaming-inside-a-transaction) |
| Import a batch or change every match | `insert_all`, `update_all`, `delete_all` | [Inventory](examples/bulk.rs) |
| Return every changed record within a limit | `insert_all_returning`, `update_all_returning`, `delete_all_returning` | [Bulk results](../../docs/database.md#returning-bulk-records) |
| Reuse a row or create it by unique key | `find_or_create`, `create_or_find`, `Creation` | [Concurrent writers](../../docs/database.md#find-or-create) |
| Accept only newer, cheaper bids across SKU spellings | `and_lower`, `if_newer`, `replace_if_lower` | [Conditional bids](../../docs/database.md#conditional-bids) |
| Skip stale or repeated supplier quotes | `Conflict::if_newer` | [Versioned upserts](../../docs/database.md#accepting-only-newer-versions) |
| Replace selected values on a unique conflict | `Conflict::on`, `replace`, `on_conflict` | [Supplier prices](examples/upserts.rs) |
| Save only changed values | `book.edit`, `Edit::into_update` | [Tracking edits](../../docs/database.md#tracking-edits-to-a-loaded-record) |
| Edit children under a composite owner | `KeyedHasMany::nested`, `allow_unlink`, `save` | [Set lists](../../docs/database.md#nested-writes-with-composite-owners) and [recordings](../../docs/database.md#unlinking-part-of-a-composite-key) |
| Validate and save a parent and children together | `HasMany::nested`, `cast`, `save`, `apply` | [Nested changesets](../../docs/database.md#nested-changesets) |
| Unlink or delete a loaded child during a save | `allow_unlink`, `allow_delete`, `ChildChange` | [Explicit removal](../../docs/database.md#removing-children-explicitly) |
| Write one child in a collection | `insert`, `insert_by_key`, `update_by_key`, `delete_by_key` | [Has-many writes](../../docs/database.md#writing-through-a-has-many-association) |
| Issue, activate or revoke a member’s card | `insert`, `update`, `delete` | [Has-one writes](../../docs/database.md#writing-through-a-has-one-association) |
| [Distinguish stale edits from missing rows](../../docs/database.md#checked-writes) | `#[lock_version]`, `expect_version`, `guard`, `update_checked`, `WriteOutcome` | [Notes revisions](../../examples/notes/src/model.rs) |
| Share books across UUID shelves | `through`, `replace_by_keys` | [Mixed keys](../../docs/database.md#mixing-uuid-and-integer-keys) |
| Add, pin or remove a reading-list entry | `attach`, `update_link`, `detach` | [Many-to-many writes](../../docs/database.md#many-to-many-writes) |
| Replace a complete reading list and preserve pins | `replace`, `replace_by_keys`, `replace_in` | [Set replacement](../../docs/database.md#replacing-a-reading-list) |
| Load a card, an optional borrower or a reading list | `has_one`, `has_many`, `through` | [Lending](examples/lending.rs) |
| Delete one record with a version check | `Book::delete`, `optimistic_lock`, `delete_checked` | [Scoped deletes](../../docs/database.md#scoped-deletes) |
| Read by two to eight required owner columns | `inner_join`, `children_many`, `parents`, `preload_per_parent` | [Composite reads](../../docs/database.md#reading-composite-associations) and [three-column links](../../docs/database.md#linking-three-or-more-columns) |
| Load parents, children and grandchildren | `preload`, `WithChildren`, `db.all` | [Nested preloads](../../docs/database.md#nested-preloads) |
| Follow a book to its borrower and optional card | `preload`, `WithParent`, `WithChild` | [Mixed relationships](../../docs/database.md#loading-a-borrower-and-card) |
| Keep the loaded owner on each child | `with_inverse`, `WithParent` | [Reusing a loaded parent](../../docs/database.md#reusing-a-loaded-parent) |
| Load a member’s card and loans together | `preload`, `WithRelations` | [Sibling associations](../../docs/database.md#loading-sibling-associations) |
| Resume one collection in a page of parents | `join_per_parent`, `after` | [Resuming one shelf](../../docs/database.md#resuming-one-shelf) |
| Keep the top matches for each parent | `preload_per_parent` | [Per-parent limits](../../docs/database.md#per-parent-limits) |
| Compare an inner row with its outer row | `eq_outer`, `gt_outer`, `lt_outer`, `exists` | [Correlated subqueries](../../docs/database.md#correlated-subqueries) |
| Filter by a page or a scalar value | `in_query`, `eq_query`, `correlate` | [Projected subqueries](../../docs/database.md#comparing-against-a-selected-column) |
| Combine typed result pages | `project`, `union`, `intersect`, `except` and their `_all` variants | [Set operations](../../docs/database.md#combining-query-results) |
| Compare nearby rows and values | `lag`, `lead`, `nth_value`, `range_by`, `exclude` | [Neighbors and price ranges](../../docs/database.md#neighboring-values-and-price-ranges) |
| Reuse a page in one statement | `project`, `cte`, `filter` | [Common table expressions](../../docs/database.md#common-table-expressions) |
| Filter parents without repeating them | `exists`, `exists_where`, `missing` | [Association filters](../../docs/database.md#association-filters) |
| Follow parents or descendants | `recursive`, `select`, `AtDepth` | [Recursive associations](../../docs/database.md#recursive-associations) |
| Read pairs in one statement | `inner_join`, `left_join`, `on` | [Association joins](../../docs/database.md#association-joins) |
| Read selected fields from each model | `join.select(left, right)`, `db.all` | [Selecting joined fields](../../docs/database.md#selecting-joined-fields) |
| Join nested or sibling associations | `join.inner_join`, `join.left_join_from_source` | [Joining multiple associations](../../docs/database.md#joining-multiple-associations) |
| Summarize children per parent | `join.group_by(keys)?`, `db.grouped` | [Grouping joined rows](../../docs/database.md#grouping-joined-rows) |
| Recover a rejected group inside a transaction | `tx.savepoint`, `SavepointSession`, `SavepointError` | [Booking fallback](../../docs/database.md#savepoints) |
| Claim jobs without waiting for another worker | `LockingSession`, `RowLock`, `set_lock_timeout` | [Work queue](examples/locks.rs) |
| Choose a transaction snapshot | `TransactionIsolation`, `Isolation` | [On-call roster](../../docs/database.md#transaction-isolation) |
| Identify a failed step and roll back earlier writes | `plan`, `tap`, `then`, `run` | [Named steps](../../docs/database.md#named-transaction-steps) |
| Test real writes and roll back successful results | `db.sandbox`, `db.sandbox_at`, `plan.sandbox`, `SandboxError` | [Testing with rollback](../../docs/database.md#testing-with-rollback) |
| Commit several operations together | `Database`, `Session`, `Postgres` | [Transactions](examples/transaction.rs) |

Run `scripts/showcase upserts` for [composite and partial unique keys](../../docs/database.md#upserts) and two writers competing for the same price. Existing `Change::Index` declarations now need `predicate: None` to keep their original SQL.

Run `scripts/showcase bulk` for [typed bulk writes](../../docs/database.md#bulk-writes) on disposable PostgreSQL. Choose affected counts or a bounded vector of returned records.

Run `scripts/showcase lending` to follow [both directions of a reading list](examples/lending.rs). It exercises the same `pack_db` API that Notes and Dispatch use. Earlier preview declarations like `pub Note::revisions(id)` now start with `pub has_many Note::revisions(id)`. The explicit keyword distinguishes a page of children from a single optional child.

Run `scripts/showcase constraints` to keep a setup booking, undo a rejected pair and choose a backup on the same connection. Read [casting and database errors](../../docs/database.md#casting-and-database-errors) for the two validation stages.

## Start with a transaction

Run `scripts/showcase notes` from the repository root with the [showcase prerequisites](../../README.md#see-it-work). Read the [standalone example](examples/transaction.rs) alongside the output. It uses the Notes table created by the harness.

1. Insert a note with a bound value and decode its ID and [creation time](../../docs/database.md#utc-timestamps). Bind that instant in a filter and verify the minimum and maximum agree.
2. Run a typed SELECT through the same session. The transaction sees the new note. A second connection cannot see it.
3. Return the ID from `db.sandbox` and check the note is absent after rollback.
4. Submit an empty body and check PostgreSQL reports a typed check constraint error. The service's two test records remain intact.
5. Test a [named transaction](../../docs/database.md#named-transaction-steps) with `plan.sandbox()`. Insert a note and revision and verify cleanup. Run the plan again with a duplicate revision step. Check that the error identifies `duplicate_revision` and that both successful inserts rolled back.
6. Register an [after-commit callback](../../docs/database.md#transaction-callbacks) inside a savepoint. Check that a failed callback leaves one committed note and revision and the next callback still runs.

Import `pack_db::{Database, Postgres, Session}`. Construct a client with `Postgres::new(5432, "pack", "pack_app")` inside the isolated sandbox.

| Operation | Semantics |
| --- | --- |
| `db.all(select)` | A bounded page in a read-only transaction |
| `db.next_batch(&mut scan)`, `tx.next_batch(&mut scan)` | Fetch one page and advance its [cursor](../../docs/database.md#keyset-pages-and-batch-reads) after successful decoding |
| `db.pluck(select, fields)`, `db.pick(select, fields)` | [Select specific fields](../../docs/database.md#projections-and-aggregates) for a page or its first ordered row |
| `db.pluck_one(select, fields)` | Read an optional projection and reject duplicates |
| `db.aggregate(select, expressions)`, `db.aggregate_all(select, expressions)` | Calculate counts, extrema, sums or averages for the page or filtered scope |
| `db.all(select.window(fields, values)?)` | [Window reports](../../docs/database.md#window-reports) with ranks and moving aggregates |
| `db.grouped(select.group_by(keys)?, measures)` | [Per-key calculations](../../docs/database.md#grouped-reports) with bound HAVING conditions |
| `db.pluck(select.distinct(), fields)`, `db.pluck(select.distinct_on(keys)?, fields)` | [Unique values or the first ordered row per key](../../docs/database.md#distinct-values-and-first-matches) |
| `db.count(select)`, `db.count_all(select)` | Count the page or every matching row |
| `db.exists(select)` | Test for a match without loading a record |
| `db.first(select)`, `db.last(select)` | [Ordered endpoints](../../docs/database.md#counts-and-single-records) across the entire filtered range |
| `db.optional(select)` | Zero or one result, overriding the query limit to detect a second match |
| `db.child`, `db.child_per_parent` | Zero or one child per parent, rejecting duplicates |
| `db.through` | A shared page of join records followed by one query for distinct targets |
| `db.children`, `db.children_many`, `db.parents` | Explicit association reads with key validation, one shared page per query |
| `db.find_or_create(change, key)`, `db.create_or_find(change, key)` | Return the existing or newly created model with [Creation](../../docs/database.md#find-or-create) |
| `db.insert(change)`, `db.update(change)`, `db.delete(change)` | One automatic transaction returning an optional decoded record |
| `tx.insert(change)`, `tx.update(change)`, `tx.delete(change)` | Same operations inside a transaction with `WriteSession` in scope |
| `tx.lock(select, mode)`, `tx.lock_first(select, mode)` | [Lock rows](../../docs/database.md#row-locks) through commit or rollback |
| `db.transaction_at(level, op)`, `db.begin_at(level)` | Choose [isolation](../../docs/database.md#transaction-isolation) for a callback or a manually completed transaction |
| `db.plan(name, op)` | Build an inspectable plan. Add named steps with `then` or `tap` and execute once with `run` or `run_at` |
| `db.transaction_with_callbacks(op)` | Register `after_commit` and `after_rollback` on the borrowed transaction. Inspect both the database result and [callback failures](../../docs/database.md#transaction-callbacks) |
| `db.transaction(op)` | Commit on success and roll back on callback error |
| `tx.fetch(query)`, `tx.all(select)` | Static typed statements and generated reads on the same session |

Import `Session` for projected, grouped, distinct and aggregate reads inside a transaction. For joined reports, `GroupBy<L, K, R>` uses left keys and right calculations. Existing `GroupBy<M, K>` annotations still work. Explicit `grouped::<M, K, A>` calls need a fourth argument for the measure model, usually inferred with `_`. Drivers that override `grouped` must support this extra model parameter or inherit the default method.

Custom session implementations provide `dialect` and `select` for generated reads. Any driver overriding `pluck` should accept `impl Into<Pluck<M>>` for its query parameter or inherit the provided implementation. Exhaustive `FetchError` matches should handle `Build`, `MissingOrder`, `MissingScalar` and `InvalidCursor`. Exhaustive `BuildError` matches need `ProjectionNullability`, `NullableCursor`, `CursorOrder`, `UngroupedOrder`, `DistinctOrder` and `UnsupportedDialect`.

The [transaction error](model/src/database.rs) separates begin, operation, rollback and commit failures. A failed rollback preserves the operation error. Treat an unknown commit outcome as requiring reconciliation. The adapter never retries.

Use only trusted generated SQL and static statements. For local workers, [share a bounded pool](../../docs/database.md#connection-pooling) with `db.with_pool(4, wait)?`. On Unix, [connect through a local mutual TLS proxy](../../docs/database.md#postgresql-through-a-mutual-tls-proxy) with `Postgres::via_mtls_proxy`. Direct remote connections and passwords remain unsupported. The [driver contract](../../docs/database.md#adding-a-driver) explains portability and the limits of the text representation.

See [typed writes and associations](../../docs/database.md#typed-writes-and-associations) for scope and rollback behavior. The [PostgreSQL checklist](../../docs/database-roadmap.md) tracks coverage and outstanding work.

## Moving from separate database packages

For a typed application, replace the old database dependencies with `pack_db`. For Bazel, use `@rattle_pack//crates/db:pack_db`.

| Previous import | Current import |
| --- | --- |
| `pack_model::Id` | `pack_db::Id` |
| `pack_model::database::{Database, Session}` | `pack_db::{Database, Session}` |
| `pack_postgres::Postgres` | `pack_db::Postgres` |
| `pack_postgres::{Error, PgTransaction}` | `pack_db::postgres::{Error, PgTransaction}` |
| `pack_repo::LocalRepo` | `pack_pg_wire::LocalRepo` for direct wire access |

Only add [`pack_pg_wire`](pg_wire) if you use the low-level client directly. Pin it to the same Git revision as `pack_db`. For Bazel, its target is `@rattle_pack//crates/db/pg_wire:pack_pg_wire`.

Schema declarations live in `pack_db::schema` so they stay distinct from the query types `Table` and `Column`. If you installed Notes or Dispatch from SQL files, check the [example upgrade paths](../../docs/database-compatibility.md#upgrading-an-existing-project) before running migrations.

For driver authors, [`pack_model`](model) provides the portable contracts at `//crates/db/model:pack_model`. It and the wire client build independently using only the standard library. The [PostgreSQL module](src/postgres.rs) connects them.
