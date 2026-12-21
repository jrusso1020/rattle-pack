# Database feature checklist

The target is the practical PostgreSQL functionality of [Ecto](https://hexdocs.pm/ecto/Ecto.Repo.html) and [Active Record](https://guides.rubyonrails.org/active_record_basics.html). Track observable behavior here. Check off a capability only with an independent consumer and appropriate regression tests. A working local demonstration does not establish production readiness. Expand this list as differences surface.

## PostgreSQL

### Records and relationships
- [x] Typed record declarations, mapped columns, bounded text, optional fields, booleans and signed integers. [Model example](../crates/db/examples/models.rs)
- [x] Bounded association loads and batched parent lookups. [Association example](../crates/db/model/examples/associations.rs)
- [x] Declare both ends of one-to-many relationships. [Notes revisions](../examples/notes/src/model.rs) and [Dispatch projects and tickets](../examples/dispatch/src/store.rs) use the generated relationships. [Both directions tested](../crates/db/src/write_tests.rs).
- [x] One-to-one associations with a missing child and explicit rejection of multiple matches. [Card example](../crates/db/examples/lending.rs) and [cardinality tests](../crates/db/src/association_tests.rs).
- [x] Nullable foreign keys with no lookup for absent keys and stable batch ordering. [Borrower tests](../crates/db/src/association_tests.rs).
- [x] Many-to-many reads through an explicit join model with required keys, shared targets and deduplication. One HasMany followed by one BelongsTo. [Reading lists](../crates/db/examples/lending.rs) and [independent link checks](../scripts/test-lending).
- [x] [Nested, filtered has-many preloads](database.md#nested-preloads) preserve parent pages, child order and empty groups. [Lending](../crates/db/examples/lending.rs) loads 64 members, 64 loans and 64 reading-list entries in three SELECTs. [Query counts and errors](../crates/db/src/association_tests.rs).
- [x] [Per-parent limits](database.md#per-parent-limits) on filtered PostgreSQL has-many preloads. [Lending](../crates/db/examples/lending.rs) compares every ID with a lateral query across unequal groups and a tie. [Budget and ordering tests](../crates/db/src/association_tests.rs).
- [x] [Nested has-one and belongs-to preloads](database.md#loading-a-borrower-and-card) with optional and required links. [Lending](../crates/db/examples/lending.rs) shares each distinct borrower within one level and detects a duplicate on a full page. [Traversal and failure tests](../crates/db/src/association_tests.rs).
- [x] [Sibling preloads](database.md#loading-sibling-associations) with separate limits and branch errors. [Lending](../crates/db/examples/lending.rs) loads 64 members, cards and loans in three SELECTs. [Nested branch tests](../crates/db/src/association_tests.rs).
- [x] Direct UUID associations with required and nullable links, one-to-one and one-to-many declarations, scoped writes, joins and nested preloads. [Editions, copies and covers](../crates/db/examples/migrations.rs) and [negative cases](../crates/db/src/association_tests.rs).
- [x] [UUIDs on either end of a many-to-many relationship](database.md#mixing-uuid-and-integer-keys). [Lending](../crates/db/examples/lending.rs) exercises mixed keys, shared books, duplicate links, rollback and replacement across 65 UUIDs. [Independent SQL](../scripts/test-lending) checks retained metadata.
- [x] [Nested changesets with UUIDs](database.md#nested-writes-with-uuid-keys). [Album credits](../crates/db/examples/nested.rs) exercise creation, edit, unlink and rollback. [Ownership tests](../crates/db/src/nested_tests.rs) and [independent SQL](../scripts/test-nested).
- [ ] Inverse identity across traversal levels. Check repeated paths and avoid duplicate loads or reference cycles.
- [ ] Composite and alternate keys for model identity, associations and scoped writes. Exercise a shared key component across two tenants.
- [ ] Schema prefixes across reads, writes, migrations and associations. Test identical table names in two schemas.
- [x] [Generated and insert-only fields](database.md#generated-and-insert-only-fields) in [Notes](../examples/notes/src/model.rs) and [Dispatch](../examples/dispatch/src/store.rs). [Write tests](../crates/db/src/write_tests.rs) cover rejected assignments. [Inventory](../crates/db/examples/bulk.rs) reads defaults and recomputed values.
- [x] [Automatic creation and update timestamps](database.md#automatic-timestamps) use PostgreSQL statement time. [Inventory](../crates/db/examples/bulk.rs) and [independent SQL](../scripts/test-bulk) cover replays, changed rows, bulk writes, upserts and rollback.
- [ ] Virtual fields and embedded records. Exercise nested validation, NULL and serialization.

### PostgreSQL field types
- [x] [UTC timestamps](database.md#utc-timestamps) with microsecond precision, explicit offsets and nullable legacy events. [Notes](../scripts/notes), [Dispatch upgrades and SQL checks](../scripts/dispatch) and [model and query tests](../crates/db/src/projection_tests.rs).
- [x] [Exact decimal fields](database.md#exact-decimals), bound writes, precision and scale validation and aggregates. [Supplier rates](../crates/db/examples/upserts.rs) and [field and calculation tests](../crates/db/src/projection_tests.rs).
- [x] Fixed-precision numeric migrations with explicit rounding behavior for independent SQL writers. [Schema rendering](../crates/db/src/postgres/schema.rs) and [SQL checks for overflow, NaN and rounding](../scripts/test-upserts).
- [x] [UUID fields](database.md#uuid-keys-and-relationships), typed bindings, nullable values, canonical output and malformed input. [Model tests](../crates/db/src/projection_tests.rs), [Notes](../scripts/notes) and [Dispatch](../scripts/dispatch).
- [x] Assigned and generated UUID primary keys with typed foreign keys, ordered scans and duplicate handling. [Book migrations](../crates/db/examples/migrations.rs) and [PostgreSQL checks](../scripts/test-migrations).
- [x] [Dates, times and local timestamps](database.md#calendar-dates-and-local-times) preserve local readings at microsecond precision. [Room hours](../crates/db/examples/constraints.rs) and [independent SQL](../scripts/test-constraints) check two session time zones and a rejected edit.
- [x] [Typed arrays](database.md#postgresql-arrays) with nullable columns and elements, empty arrays, escaping, rectangular bounds and containment queries. [Routes](../crates/db/examples/fields.rs) and [independent SQL](../scripts/test-fields) check text, mapped labels and a room grid. [Decoder tests](../crates/db/src/projection_tests.rs) cover malformed inputs.
- [x] [JSONB fields](database.md#jsonb-documents), exact numbers, containment, top-level keys and path equality. [Route instructions](../crates/db/examples/fields.rs) distinguish missing keys, JSON null and SQL NULL. [Codec and query tests](../crates/db/src/jsonb_tests.rs) and [independent SQL](../scripts/test-fields).
- [x] [Bounded binary fields](database.md#binary-fields) distinguish NULL, empty data and arbitrary bytes. The [book cover upgrade](../crates/db/examples/migrations.rs) and [independent SQL](../scripts/test-migrations) verify all 4,095 bytes and reject a larger direct write.
- [x] [Mapped enums](database.md#mapped-enums) with explicit labels or signed codes. [Dispatch](../examples/dispatch/src/store.rs) keeps status and priority distinct. The [parcel example](../crates/db/examples/fields.rs) rejects a new native enum label and rolls back a write when the server returns it.
- [ ] Ranges with inclusive, exclusive, empty and unbounded endpoints.
- [x] [Custom fields](database.md#custom-fields) with separate external and database decoding, binding and comparison. [Notes](../examples/notes/src/model.rs) shares a validated body across revisions. [Model tests](../crates/db/src/projection_tests.rs) check casts, reads, filters and changes.

### Writes and validation
- [x] Typed single-row inserts and scoped updates with bound values, NULL, defaults and model-ordered RETURNING. [Standalone consumer](../crates/db/examples/migrations.rs) and [independent SQL checks](../scripts/test-migrations).
- [x] Compare-and-increment optimistic locking, stale detection, unique conflict skipping and multi-record rollback. [Notes acceptance](../scripts/test-server.py) and [Dispatch acceptance](../examples/dispatch/acceptance.py).
- [x] Explicit writable fields, required values, optional inputs and ordered casting errors. [Dispatch forms](../examples/dispatch/src/input.rs), [Notes body](../examples/notes/src/model.rs) and [casting tests](../crates/db/src/model_tests.rs).
- [x] Dirty tracking with no-op edits, reverted changes and nullable fields. [Tracked book edit](../crates/db/examples/migrations.rs) and [snapshot tests](../crates/db/src/write_tests.rs).
- [x] Named text formats, inclusive integer ranges and text membership with translation keys and safe interpolation data. [Loan form](../crates/db/examples/models.rs), [Dispatch rules](../examples/dispatch/src/store.rs) and [boundary tests](../crates/db/src/model_tests.rs).
- [x] Named unique, foreign-key, exclusion and check constraint errors mapped to fields. [Booking consumer](../crates/db/examples/constraints.rs), [redaction tests](../crates/db/pg_wire/src/lib.rs) and [HTTP conflict response](../examples/dispatch/acceptance.py).
- [x] Scoped single-row deletes with RETURNING, stale version guards and foreign-key rejection. [Builder tests](../crates/db/src/write_tests.rs) and [live rollback checks](../crates/db/examples/lending.rs).
- [x] Multi-row inserts and scoped set-based updates and deletes with affected counts, binding limits and rollback. [Inventory import](../crates/db/examples/bulk.rs), [statement tests](../crates/db/src/write_tests.rs) and [independent SQL](../scripts/test-bulk).
- [x] Bulk RETURNING with typed decoding, explicit row limits and conflict-skip behavior. [Inventory import](../crates/db/examples/bulk.rs), [driver tests](../crates/db/model/src/database.rs) and [independent SQL](../scripts/test-bulk).
- [x] Selected-field upserts with composite conflict keys and partial indexes on IS NULL or IS NOT NULL. [Supplier catalog](../crates/db/examples/upserts.rs), [batch and policy tests](../crates/db/src/write_tests.rs) and [independent SQL](../scripts/test-upserts).
- [x] [Versioned upserts](database.md#accepting-only-newer-versions) skip stale and equal inputs and advance the version with the selected fields. [Competing suppliers](../crates/db/examples/upserts.rs), [validation and batch tests](../crates/db/src/write_tests.rs) and [independent SQL](../scripts/test-upserts).
- [ ] Additional conflict conditions and expression indexes. Verify that index inference and update conditions remain independent.
- [x] [Has-many child inserts and scoped updates](database.md#writing-through-a-has-many-association) from a parent record or key. [Notes](../examples/notes/src/model.rs), [Dispatch](../examples/dispatch/src/store.rs), [owner protection](../crates/db/src/write_tests.rs) and [find-or-create scoping](../crates/db/src/creation_tests.rs).
- [x] [Has-one inserts, updates and deletes](database.md#writing-through-a-has-one-association) and owner-scoped has-many deletes. [Lending](../crates/db/examples/lending.rs) checks conflicts, stale requests, missing parents and rollback. [Builder tests](../crates/db/src/write_tests.rs) and [independent SQL](../scripts/test-lending).
- [x] [Many-to-many writes](database.md#many-to-many-writes) using an explicit join model. [Lending](../crates/db/examples/lending.rs) adds, pins and removes shared books. [Key protection](../crates/db/src/write_tests.rs), [lookup scope](../crates/db/src/creation_tests.rs) and [independent SQL](../scripts/test-lending).
- [x] [Named transaction steps](database.md#named-transaction-steps) with typed results, offline validation and failure attribution. [Notes](../examples/notes/src/model.rs), [Dispatch](../examples/dispatch/src/store.rs), [duplicate revision rollback](../crates/db/examples/transaction.rs) and [lifecycle tests](../crates/db/src/plan_tests.rs).
- [x] [Nested changesets](database.md#nested-changesets) for one bounded has-many collection. Reject repeated or unrelated IDs, report errors by input position, retain omitted children and roll back failed saves. [Playlists](../crates/db/examples/nested.rs), [validation and write tests](../crates/db/src/nested_tests.rs) and [independent SQL](../scripts/test-nested).
- [x] [Explicit has-many removal](database.md#removing-children-explicitly). Keep omitted records, unlink only nullable associations, require opt-in deletion and roll back a moved target. [Playlist queue](../crates/db/examples/nested.rs), [policy and scope tests](../crates/db/src/nested_tests.rs) and [independent SQL](../scripts/test-nested).
- [x] [Replace a set of many-to-many links](database.md#replacing-a-reading-list). Preserve retained pins and shared targets. [Lending](../crates/db/examples/lending.rs) checks competing writers, empty sets, rollback and 65 links. [Scope and write tests](../crates/db/src/link_tests.rs) and [independent SQL](../scripts/test-lending).
- [x] [Transaction callbacks](database.md#transaction-callbacks) after confirmed commit or rollback. [Savepoint transfer and uncertain outcomes](../crates/db/src/callback_tests.rs), [post-commit failure in Notes](../crates/db/examples/transaction.rs), [serialization rejection](../crates/db/examples/isolation.rs) and [independent SQL](../scripts/notes).

### Query and transaction semantics
- [x] Bound equality, greater-than and IN filters, ordered keyset pages and optional single-row reads. [Query example](../crates/db/model/examples/typed_query.rs)
- [x] Explicit transactions, isolation of uncommitted writes, rollback and uncertain commit handling. [Transaction example](../crates/db/examples/transaction.rs)
- [x] NULL and non-NULL predicates with stable [association bindings](../crates/db/model/src/select_tests.rs) and [live reads](../crates/db/examples/migrations.rs).
- [x] Pattern matching with LIKE, ILIKE and explicit wildcard escaping. [Builder tests](../crates/db/model/src/select_tests.rs), [books](../crates/db/examples/migrations.rs) and [Dispatch search](../examples/dispatch/acceptance.py).
- [x] Composable typed read predicates with OR, negation, reusable scopes and dynamic grouping. [Builder tests](../crates/db/model/src/select_tests.rs), [Notes lookup](../examples/notes/src/model.rs), [Dispatch focus](../examples/dispatch/acceptance.py) and [independent SQL](../scripts/dispatch).
- [x] Scalar and tuple projections, nullable fields, ordered pick and duplicate-rejecting lookups. [Projection tests](../crates/db/src/projection_tests.rs), [Notes](../examples/notes/src/model.rs) and [Dispatch](../examples/dispatch/src/store.rs).
- [x] Page and filtered-scope calculations for non-null and distinct counts, min/max, integer sum and decimal average. [Supplier catalog](../crates/db/examples/upserts.rs) and [independent SQL](../scripts/test-upserts).
- [x] GROUP BY and HAVING with scalar and tuple keys, bound thresholds, NULL groups, row counts and ordered results. [Supplier reports](../crates/db/examples/upserts.rs), [boundary tests](../crates/db/src/projection_tests.rs) and [independent SQL](../scripts/test-upserts).
- [x] DISTINCT and PostgreSQL DISTINCT ON projections with nullable keys, ordering rules and result limits. [Cheapest active quotes](../crates/db/examples/upserts.rs), [rejected queries](../crates/db/src/projection_tests.rs) and [independent ranking](../scripts/test-upserts).
- [x] One typed inner or left join over a declared association, with full record pairs, right-side ON filters, aliases and ordered row limits. [Lending](../crates/db/examples/lending.rs), [query tests](../crates/db/src/join_tests.rs), [Notes history](../examples/notes/src/model.rs) and [Dispatch inbox](../examples/dispatch/src/store.rs).
- [ ] Multiple joins, typed projections across both sides, joined aggregates and per-parent pagination. Check repeated keys at page boundaries.
- [ ] Correlated subqueries, EXISTS predicates and projection-safe set operations. Verify outer references, compatible result types and parameter numbering.
- [ ] Common table expressions and general window projections. Verify partitioning, ranking and frame boundaries beyond the built-in per-parent preload.
- [x] Bounded and total counts, existence checks and ordered first and last reads on a database or transaction. [Inventory example](../crates/db/examples/bulk.rs), [adapter tests](../crates/db/model/src/database.rs), [Notes](../examples/notes/src/model.rs) and [Dispatch](../examples/dispatch/src/store.rs).
- [x] Lookup-first and insert-first find-or-create under contention at Read Committed. [Supplier catalog](../crates/db/examples/upserts.rs), [statement tests](../crates/db/src/creation_tests.rs) and [independent SQL](../scripts/test-upserts).
- [x] Ascending and descending keyset pages and resumable batches by one scoped, non-null ID. [Inventory audit](../crates/db/examples/bulk.rs), [cursor and boundary tests](../crates/db/model/src/select_tests.rs) and [Dispatch pages](../examples/dispatch/src/store.rs).
- [x] [Composite keyset cursors and scan ranges](database.md#composite-cursors-and-worker-ranges) over two to eight non-null fields with independent sort directions. [Inventory restart and split](../crates/db/examples/bulk.rs), [scope and range tests](../crates/db/model/src/select_tests.rs) and [typed session tests](../crates/db/src/projection_tests.rs).
- [ ] Nullable and text cursor keys with explicit NULL ordering and database collation coverage.
- [ ] Transaction-bound result streaming with early exit and cleanup.
- [ ] Explain typed queries without executing them or exposing sensitive values.
- [x] Savepoints, nested transactions and recovery after ordinary statement errors. [Booking fallback](../crates/db/examples/constraints.rs), [control tests](../crates/db/src/savepoint.rs) and [independent SQL](../scripts/test-constraints).
- [x] Explicit Read Committed, Repeatable Read and Serializable transactions. The [on-call roster](../crates/db/examples/isolation.rs) demonstrates concurrent commits, stale writes and conflicting decisions on separate rows. [Wire tests](../crates/db/pg_wire/src/transaction.rs) and [independent SQL](../scripts/test-isolation).
- [x] Typed pessimistic locks, NOWAIT, SKIP LOCKED and transaction-local lock timeouts. [Work queue](../crates/db/examples/locks.rs), [SQL and decoding tests](../crates/db/src/postgres/locking.rs) and [independent SQL](../scripts/test-locks).

### Schema and operations
- [x] Forward migration history, status, targets, locking, drift detection, typed creation, add-column and indexes. [Migration example](../crates/db/examples/migrations.rs)
- [ ] Rename, modify, remove, reversible migrations, schema dumps, introspection, versioned snapshots and migration tooling.
- [ ] PostgreSQL-specific extensions, indexes, deferrable constraints, defaults, composite keys and safe nontransactional operations.
- [ ] Supported authenticated transport, verified TLS, pooling, cancellation, backpressure, timeouts and connection recovery.
- [ ] Prepared statement reuse, transaction-aware test isolation, query instrumentation, redaction and performance baselines.

## Release and subsequent drivers

1. [ ] Reconcile the checklist with reference documentation, close gaps and publish explicit capability and compatibility tables. Verify all documented examples, concurrency, errors and upgrade paths on supported PostgreSQL versions.
2. [ ] Run full Cargo, Rattle, Bazel and external consumer gates, complete the open-source release review and confirm publication authority before pushing or publishing.
3. [ ] After PostgreSQL release, implement SQLite with the common behavioral suite and document SQLite-specific differences.
4. [ ] Repeat for MySQL with real server tests for generated keys, locking, upserts, transaction boundaries and type behavior.
