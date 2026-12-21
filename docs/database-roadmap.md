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
- [ ] Nested and filtered eager loads with query-count checks, inverse identity and association replacement policies.
- [ ] Composite and alternate keys, schema prefixes, generated fields, timestamps, virtual and embedded records.
- [ ] PostgreSQL codecs for decimal, date/time, UUID, arrays, JSONB, binary data, enums, ranges and custom types. Verify round trips and precision.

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
- [ ] Additional conflict conditions, expression indexes and conflict updates with version comparisons.
- [ ] Nested changesets, association writes, deletion policies, transaction plans and after-commit behavior.

### Query and transaction semantics
- [x] Bound equality, greater-than and IN filters, ordered keyset pages and optional single-row reads. [Query example](../crates/db/model/examples/typed_query.rs)
- [x] Explicit transactions, isolation of uncommitted writes, rollback and uncertain commit handling. [Transaction example](../crates/db/examples/transaction.rs)
- [x] NULL and non-NULL predicates with stable [association bindings](../crates/db/model/src/select_tests.rs) and [live reads](../crates/db/examples/migrations.rs).
- [x] Pattern matching with LIKE, ILIKE and explicit wildcard escaping. [Builder tests](../crates/db/model/src/select_tests.rs), [books](../crates/db/examples/migrations.rs) and [Dispatch search](../examples/dispatch/acceptance.py).
- [x] Composable typed read predicates with OR, negation, reusable scopes and dynamic grouping. [Builder tests](../crates/db/model/src/select_tests.rs), [Notes lookup](../examples/notes/src/model.rs), [Dispatch focus](../examples/dispatch/acceptance.py) and [independent SQL](../scripts/dispatch).
- [ ] Joins, projections, aggregates, GROUP BY/HAVING, DISTINCT, set operations, subqueries, CTEs and windows.
- [x] Bounded and total counts, existence checks and ordered first and last reads on a database or transaction. [Inventory example](../crates/db/examples/bulk.rs), [adapter tests](../crates/db/model/src/database.rs), [Notes](../examples/notes/src/model.rs) and [Dispatch](../examples/dispatch/src/store.rs).
- [x] Lookup-first and insert-first find-or-create under contention at Read Committed. [Supplier catalog](../crates/db/examples/upserts.rs), [statement tests](../crates/db/src/creation_tests.rs) and [independent SQL](../scripts/test-upserts).
- [ ] Streaming, batching and explain.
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
