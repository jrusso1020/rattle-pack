# pack_model

Applications can import these types directly from [pack_db](..). Use this crate alone for driver-independent model and query code.

Validate writable fields, decode raw database rows and describe typed queries.
The library uses only the Rattle or Rust standard library.

- `Id` accepts positive signed 64-bit identities written in canonical decimal.
  It rejects signs, whitespace, leading zeroes and overflow.
- [`Uuid`](../../../docs/database.md#uuid-keys-and-relationships) accepts hyphenated UUIDs in either case.
  Use `Uuid::from_bytes` for 16 raw bytes. Both representations bind as lowercase text.
- `Text` keeps nonblank printable ASCII exactly as provided, including
  punctuation and leading or trailing spaces. Its byte limit is chosen by
  the caller. Empty, oversized, nonprintable and all-space fields get distinct
  validation codes.
- [PostgreSQL ranges](../../../docs/database.md#postgresql-ranges) model
  dates, timestamps, exact decimals and integers with typed bounds.
- [JSONB documents](../../../docs/database.md#jsonb-documents) preserve exact
  numbers and distinguish JSON null, missing keys and SQL NULL.
- [PostgreSQL arrays](../../../docs/database.md#postgresql-arrays) support
  typed elements, explicit bounds, NULL elements, containment and overlap.
  Model an optional column with `Option<PgArray<i64>>`.
- [Mapped enums](../../../docs/database.md#mapped-enums) use `db_enum!`
  to map each variant to a text label or signed integer. Unknown values
  fail decoding even on an optional column.
- [Custom fields](../../../docs/database.md#custom-fields) share a decoder
  between stored records and projected values. Implement `CustomField` to
  use a checked application type in a declaration.
- [Binary fields](../../../docs/database.md#binary-fields) preserve up to
  4,095 raw bytes. Empty input and SQL NULL are distinct. The PostgreSQL
  driver binds the hex representation separately from the statement.
- [Field rules](src/validate.rs) validate allowed text values, named formats and signed integer ranges. Use [the model guide](../../../docs/database.md#field-rules) for error keys and translation.
- `Changeset<T>` is a validated application write or a list of field errors.
  [Cast decoded inputs](src/changeset.rs) with `cast!` for required fields or
  `Params` for optional values. A model column supplies the type and validation.
  [Typed writes](src/write.rs) can map immediate constraint errors to model fields.
  Use a write type that contains just the fields the caller can set.
- [Field write rules](../../../docs/database.md#generated-and-insert-only-fields)
  apply to mapped column names. Mark database-supplied fields `#[generated]`
  and creation-only values `#[insert_only]`. Both stay in the returned model.
  An all-default insert requires `insert()?.default_values()?`.
- [Calendar dates and local times](../../../docs/database.md#calendar-dates-and-local-times)
  use `Date`, `Time` and `LocalTimestamp`. They reject offsets. Use `Timestamp`
  to compare instants across time zones.
- [Automatic timestamps](../../../docs/database.md#automatic-timestamps)
  use PostgreSQL's statement time. Mark one required timestamp
  `#[updated_at]` to maintain it on edits, bulk writes and upserts.
  The schema supplies the initial values.
- [Conflict policies](src/write/conflict.rs) choose a unique target and which
  proposed values to copy on conflict. See [upserts](../../../docs/database.md#upserts).
- [Find or create](../../../docs/database.md#find-or-create) derives the lookup from a typed insert and its unique key. Both strategies return the stored record.
- [Bulk statements](src/write/bulk.rs) reuse those builders for count-only writes.
  [Returning operations](src/write/returning.rs) decode full models within a shared limit.
  Preview inserts with `Insert::batch` and scoped updates or deletes with `bulk_statement` before using [the database API](../../../docs/database.md#bulk-writes).
- `Row` checks the expected field count. Its getters distinguish a missing
  column, SQL NULL, empty bytes and values that cannot form the requested type.
  Use [model!](../../../docs/database.md#typed-models) to generate the record,
  decoder and typed columns together. You can also implement `Model::from_row`
  directly for custom representations.
- `Query<M>` pairs a fixed statement with ordered bindings, a return model and
  a result cap. The repository executes the statement and enforces that cap.
  `PageLimit` admits 1–64. The caller uses an explicit SQL limit for lists.

The application controls schema, statements and placeholder positions. Keep
request values in `Param` bindings. `Query::fetch` passes the statement,
separate text bindings and count limit to an adapter closure. It checks the
returned count before decoding and reports adapter, count and indexed row
errors separately. A single-row query may return an empty result.

Run the standalone row and binding example with
`cargo run -p pack_model --example typed_query`.

The [executed contracts](src/verified.rt) specify canonical decimal parsing and
its exact value, text classification and byte preservation, indexing with
distinct missing and NULL results, and the admissible page size. Database
execution and consistency depend on the application and repository adapter.

## Typed filters and associations

The [declaration example](../examples/models.rs) uses generated columns. For manual projections, define a `Table<M>` with a schema, table name and list of selected columns
in the order expected by `Model::from_row`. Declare `Column<M, T>` values for
filters and ordering. The type `T` controls which value may be bound to that
column. For example, `Column::<Ticket, Id>::new("project_id")` takes an `Id`
filter and can be used only with a `Select<Ticket>`.

`Select` combines equality, greater-than, less-than, IN, pattern and NULL filters with AND.
Build a [Predicate](../../../docs/database.md#grouped-filters) on a column and combine
it with `and`, `or` and `negate`. Each `filter` call adds a whole group with AND.
Use [LikePattern](../../../docs/database.md#text-search) with `like` or PostgreSQL `ilike` for text.
The SQLite placeholder setting does not translate PostgreSQL operators.
Use `is_null` and `is_not_null` to test absence or presence without a binding.
Both require a projected column. Each association filter also counts toward
the term limit. Exceeding it returns `BuildError::TooManyFilters` without
changing the query. See the [PostgreSQL example](../examples/migrations.rs).

Append order terms with `order_by`. Use a unique final ordering key for
repeatable paging. Each record query binds its page limit last.
For a stable unique identity, start with an unordered query and use
[`page_by` or `batches`](../../../docs/database.md#keyset-pages-and-batch-reads).
Both preserve the scope and accept a typed checkpoint. Use a tuple of
columns and directions for a [composite cursor](../../../docs/database.md#composite-cursors-and-worker-ranges).
`batches_in` adds bounds in traversal order. Custom `next_batch` overrides
now take a `K: CursorKey<M>` parameter alongside the model. Single-ID calls
can keep `BatchCursor<M>` and infer the key when calling `next_batch`.
For explicit type arguments, use `next_batch::<M, _>`. For a UUID scan the
cursor type is `BatchCursor<M, Column<M, Uuid>>`. Generated field accessors
infer the type. Hand-written columns without a checkpoint may need an
explicit type such as `Column::<Ticket, Id>::new("id")` in this preview.
Custom `ForeignKey` implementations now specify an associated `Key` of
`Id` or `Uuid`. Each `Loaded<C, Key>` group carries that typed parent key.
[Counts and existence checks](../../../docs/database.md#counts-and-single-records)
return one scalar. Only the bounded count needs the limit binding. A query supports up to 64 filter terms, 15 filter bindings
plus the limit, and eight ordering terms.

`Dialect::Postgres` uses `$1`, `$2` and so on. Select
`Dialect::Sqlite` with `with_dialect` for `?1`, `?2` and so on; a caller
supplies the compatible database adapter. The model crate renders and
quotes validated identifiers and sends field values separately. It checks the
projection allowlist but leaves schema correspondence to application code.
Column descriptors are copyable. Keep the value returned by `nullable`,
`validate_with` or `read_with` to use the modified configuration.
`Row::i64` parses canonical signed decimal text. `Row::boolean` recognizes
`t/f`, `true/false` and `1/0`. `Row::timestamp` decodes an explicit offset
into a [UTC timestamp](../../../docs/database.md#utc-timestamps) at microsecond
precision. Declare `Timestamp` or `Option<Timestamp>` in a model.
`Row::decimal` accepts [exact finite decimals](../../../docs/database.md#exact-decimals).
The preview `Decimal` type now compares AVG results
numerically. Compare `as_str()` to include scale in equality checks.

- Declare both directions with `associations!` and the explicit `has_one` or
  `has_many` keyword. The parent key defaults to `Id`. Use `(id: Uuid)` for a UUID.
  A trailing `?` on the foreign key selects `Option<Id>` or `Option<Uuid>`.
  [Lending](../examples/lending.rs) exercises all three cardinalities.
- Build [child writes](../../../docs/database.md#writing-through-a-has-many-association)
  from a declared `has_many`. Use `insert` with a parent or `insert_by_key`
  with its unique ID. Use `update_by_key` or `delete_by_key` to test both keys.
- Use [nested changesets](../../../docs/database.md#nested-changesets) to cast
  a parent and a bounded collection. A supplied child ID must match a preloaded
  row under that parent. Omitted children stay untouched. The owner and
  [child identity](../../../docs/database.md#nested-writes-with-uuid-keys)
  independently accept `Uuid` or `Id`. Use `NestedCast<Draft>` for the validated
  draft or ordered errors.
  [Unlinking and deletion](../../../docs/database.md#removing-children-explicitly)
  require separate opt-ins. Inspect the submitted operations with `ChildChange`.
- For a [has-one write](../../../docs/database.md#writing-through-a-has-one-association),
  the unique foreign key identifies the current child. Use `insert`, `update`
  or `delete` with the parent, or their `_by_key` variants with its ID.
  Filter by child ID to guard against a replacement. Both association types
  protect the link against reassignment.
- Pass a relationship to [`inner_join` or `left_join`](../../../docs/database.md#association-joins)
  for typed pairs. The target implements `Entity` automatically through `model!`.
  Hand-written association constructors now take both typed columns after the
  key readers, in traversal order. See the [manual example](examples/associations.rs).
  The default `Database::all` and `Session::all` methods accept any sealed
  `ReadQuery`. Custom overrides must follow the new signature. Callers can
  leave the query type inferred with `db.all(query)`.
- `HasOne::preload_many` returns an optional child per parent. Its query
  fetches at most the number of parents plus one to detect multiple matches.
- Chain [`Select::preload`](../../../docs/database.md#nested-preloads) for
  filtered collections, [optional children and shared parents](../../../docs/database.md#loading-a-borrower-and-card).
  The relationship determines the result type. Let the compiler infer it.
  For callers specifying explicit type parameters, the second parameter of
  `preload` is now the association type. Each has-many query shares a page.
  PostgreSQL uses one bound ID array per child query. The SQLite renderer
  uses individual IN bindings and retains the 15-binding limit.
- For [siblings](../../../docs/database.md#loading-sibling-associations), chain
  calls on the same query. `WithRelations` holds one record and the tuple of
  related results. Handle `FetchError::PreloadBranch` in exhaustive matches.
- Use [`preload_per_parent`](../../../docs/database.md#per-parent-limits)
  to rank a filtered child selection within each PostgreSQL parent.
  Each relationship query can return up to 64 rows. Exhaustive matches should include
  `BuildError::PreloadOrder` and `PreloadError::ChildLimitExceeded`.
- Direct `ReadQuery::run` callbacks must now implement `FnMut` because a
  selection can issue multiple statements. Plain selections and joins still
  invoke the callback once. Exhaustive matches on `FetchError` should handle
  `Preload { depth, error }`. Use `?` on selection builders to return a
  `FetchError::Build` from a read function.
- `HasMany::preload` scopes a bounded child page to one parent.
  `preload_many` uses a single IN query for a group of distinct parents
  and returns parent-ordered groups. Its limit applies to the full child
  result. Use more pages if you need every child.
- `BelongsTo::preload_many` loads each distinct required parent once and
  returns the parent rows plus a zero-based parent index per child. It
  rejects missing, duplicate or unrelated parent rows. Both batched
  operations skip the adapter for empty inputs. An optional key produces
  an `Option<usize>` per child. NULL consumes no binding or parent row.
- `HasMany::through` follows two required keys on the join record. Each
  [endpoint](../../../docs/database.md#mixing-uuid-and-integer-keys) can use
  `Id` or `Uuid`. The owner key determines the argument to `get`. The target
  key determines the contents of `LinkChanges`.
  `preload_many` performs at most two queries and shares target rows.
  Link order determines the first occurrence of each target within a group.
  With a [join entity](../../../docs/database.md#many-to-many-writes), use
  `attach`, `update_link` and `detach` to write the join row. Back the pair
  with a unique key. Use `link_key` for a conflict target covering both IDs.
  [Replace the complete set](../../../docs/database.md#replacing-a-reading-list)
  with `replace` or `replace_by_keys`. Use `replace_in` on a `LinkSession`
  to compose the change with other writes in one transaction.
- Association loads validate every returned key using the model accessors
  supplied at declaration time. `BelongsTo` accepts up to 64 children. Both
  directions of the standalone `preload_many` method reserve one filter binding per distinct parent, within the
  query's 15-binding filter budget. The adapter receives an explicit row cap.

Run the [filter and association example](examples/associations.rs) with
`cargo run -p pack_model --example associations`. It uses a local adapter
callback and checks the exact scopes and binding order.

Rattle checks the actual identifier grammar, quoted identifier insertion,
numbered placeholder rendering, filter-slot admission and association
key lookup. SQL expression semantics and database results are the
adapter and application's responsibility.

## Connect a driver

The [Database and Session traits](src/database.rs) expose typed reads, explicit associations and transaction callbacks without a driver dependency. The [PostgreSQL adapter](../src/postgres.rs) is a complete example. See [adding another driver](../../../docs/database.md#adding-a-driver) for the expected wire representation and tests.

[Transaction callbacks](../../../docs/database.md#transaction-callbacks) on
`CallbackTransaction` transfer with released savepoints. `TransactionReport`
separates callback errors from the database result.

[Named plans](../../../docs/database.md#named-transaction-steps) use the ordinary
transaction runner. Each step runs at most once. A failed step retains
its name and cause in `PlanError::Step`. Explicit levels use `TransactionIsolation`.

The same Database trait exposes [migration status and forward upgrades](../../../docs/database.md#schema-migrations) when the session implements `MigrationSession`. A driver can implement this capability independently of query rendering. Implement `ReversibleMigrationSession` to opt into [explicit reversal](../../../docs/database.md#reverting-migrations).
