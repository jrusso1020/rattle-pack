# Experimental SQLite runtime adapter

Linux Rust-compatibility implementation of the existing `pack_db` Database,
Session, WriteSession, SavepointSession and MigrationSession traits. Opt-in only;
not a supported or proof-enabled native Rattle API. The native prototype and proof
reproducers are intentionally absent from this increment. No existing proof or
PostgreSQL gate is replaced by these runtime tests.

Requires installed `libsqlite3.so.0`, SQLite 3.35+ (RETURNING), Rust/Cargo and Python 3
for the HTTP consumer check. No downloaded Rust dependencies or external DB service.
The adapter is a standalone experimental crate; pack_db's dependency policy is
unchanged. The Notes feature is optional, so the default PostgreSQL build does not
link SQLite. No release/package publication is enabled.

## Use and validate

```
cargo run --offline -p pack-notes --features sqlite -- --sqlite /tmp/fresh-notes.db
```

This applies/checks reviewed SQLite migrations and serves the existing Notes routes
on 127.0.0.1:8080. No arguments and existing administrative commands retain the
PostgreSQL path. Use a fresh disposable file; prototype migration identities are
not a stable released schema and mismatches fail rather than silently upgrading.

```
cargo test --offline --manifest-path experiments/sqlite/Cargo.toml
cargo clippy --offline --manifest-path experiments/sqlite/Cargo.toml --all-targets -- -D warnings
python3 experiments/sqlite/check_http_consumer.py
```

The consumer builds unchanged Notes application source outside this workspace,
invokes its actual `--sqlite FILE` entry point, and checks HTTP create/revise,
stale-write rejection, forced failed revision insert and rollback/recovery, ordered
history, and persistence after process restart. It requires a free port 8080 and
uses only a temporary synthetic SQLite file. It terminates its processes and
removes temporary files. Unit/contract checks cover binding order/repetition and
NULL, FK enforcement, limits/cleanup, file persistence/writer contention, migration
apply/idempotence/drift/atomic failure/recovery, savepoints, transaction escape and
printable-text NUL rejection.

## Runtime boundaries

Each operation owns its connection; the application file is attached as `public`
to match model namespaces. The factory uses plain persistent paths, not memory or
URI filenames. Transactions begin IMMEDIATE; concurrent writers/installers fail
busy without automatic replay. SQL parameters remain bound. `$N` is mapped through
SQLite parameter metadata instead of treating its first occurrence as ordinal N;
generated reads already use `?NNN`. No arbitrary SQL text rewriting is used.

Rows are copied into the existing text-byte/NULL representation and decoded by
shared models. The connection/statement FFI layer is unsafe Rust and is not proved.
Native handles stay private and statements finalize on every exit. Parameters and
results have size limits; errors do not include SQL/value text. Drop attempts
rollback and closes the private connection; cleanup failures cannot return it to
a pool. Transaction operations check SQLite's autocommit state before and after
execution. Implicit engine rollback and result-budget/copy rejection poison the session;
subsequent operations and commit fail closed. A caught savepoint panic, incomplete
cleanup, or moving/replacing a session during its callback also prevents commit.
Ordinary savepoint errors remain recoverable after successful rollback/release.
Errors remain coarse strings, with no exact constraint-name classification.

Migration and shared-session application SQL use SQLite's authorizer to reject
transaction/savepoint control, PRAGMA, ATTACH and DETACH. Framework transaction and
savepoint methods own those commands. SQLite's parser defines migration statement
boundaries; failed DDL and ledger writes roll back together. Raw low-level Connection
SQL is trusted administrative code and must never contain request text.

## Explicit limits

Single-record writes and common typed reads are covered. Reversible migration hooks, bulk/streaming, row locks,
isolation options, arrays/ranges, PG JSON operators, locale-sensitive ILIKE and
PG updated-at/upsert SQL are not promoted as portable features. Unsupported schema
changes/kinds fail explicitly; remaining PostgreSQL-specific write SQL can fail at
SQLite preparation rather than being emulated. Schema rendering currently covers
simple create/add/drop tables and the scalar types used by Notes.

IDs use INTEGER PRIMARY KEY, which can reuse a deleted maximum key. UUIDs use
canonical text; the random default is not constrained to UUID version 4. Timestamp
defaults have millisecond precision, although typed timestamp text roundtrips can
retain microseconds. SQLite dynamic typing does not reproduce every PostgreSQL
storage constraint; direct SQL must respect model conventions. Large RETURNING
statements can buffer internally before the adapter sees a row cap.

Before treating this as supported functionality: review the unsafe boundary and
error policy, complete exact-head normal CI/live PostgreSQL regression, run the
opt-in checks explicitly, and resolve native adapter verification independently.
Default workspace/native CI alone does not verify this excluded experimental crate.

The experimental Notes generic storage implementation lives under
`examples/notes/src/sqlite_runtime/`, loaded only by the SQLite feature. The
default/native Notes model and concrete PostgreSQL handlers retain their original
implementation; native flat staging excludes this Rust-only subdirectory.

### Explicit driver BLOB experiment

`Connection::typed_query` accepts explicit `TransportValue` parameters and expected
`TransportKind` result columns. Binary parameters use SQLite BLOB binding, not
hex Text or prefix inference. Binary result columns require actual SQLite BLOB
storage before normalization into the existing bounded RawRows Binary codec.
NULL and a present empty BLOB remain distinct. Raw Binary input is bounded at
4095 bytes and normalized result bytes share the existing 1 MiB result budget.
The low-level caller owns trusted SQL, transaction control and error handling.

This is a driver experiment, not common Database/Session Binary support or a
portable adapter parity claim. The existing shared traits, predicates, builders
and default adapter remain unchanged; their non-PostgreSQL Binary rejection is
retained and tested. The Rust driver now also links the macOS system sqlite3
library, while Linux retains its existing libsqlite3.so.0 link.

Native driver-only validation lives outside the ordinary adapter staging peer
directory. Its explicit local transport types and two extra foreign operations
are experimental trusted C contracts; runtime diagnostics do not prove them or
constitute a native adapter theorem. The old supported acceptance path and its
actual premise inventory remain separate. The private driver harness has passed
its full theorem, typing, exact ten-used-premise conditional verdict and real
SQLite execution. Those premises cover eight existing foreign operations and
two BLOB operations; they trust C behavior and do not prove SQL semantics. The
standalone hosted guard runs it after the original acceptance succeeds, within
the same aggregate budget; package acceptance remains unchanged. The combined
hosted path still requires normal CI validation.

A future adapter-specific typed trait could offer concise explicit Binary calls,
but changes the generic `D: Database` application contract. Integrating that
capability must first preserve the legacy proof surface and pass measured native
gates. No erased registry, implicit fallback, or hidden Binary enablement is
introduced here.

### Explicit model insert experiment

`TypedSqlite::open(path)?.insert(Model::insert()?.set(Model::payload()?, &binary)?)`
uses the ordinary model change builder through a separate SQLite-owned wrapper.
`db.typed()` is a Cargo convenience for the same explicit wrapper.
It accepts plain nonempty inserts in `public`, including omitted defaults and
explicit NULL. Validated structural names and typed assignment values render
SQLite INSERT RETURNING directly; PostgreSQL SQL is never parsed or rewritten.
Returned model decoding succeeds before commit; result storage/size/decode failures
roll back. The raw Binary bound remains 4095 bytes. SQLite RETURNING retains its
ordinary trigger semantics and does not promise post-AFTER-trigger final values.

This wrapper does not shadow `Database::all`, implement generic Binary reads,
or enable Binary predicates, joins or preloads. The legacy API still rejects
Binary on SQLite/MySQL. Legacy execution bodies remain byte-identical; one additive Table metadata getter is shared. Native
support is a separate opt-in target with its own conditional foreign-contract
boundary; its status must be assessed independently from Cargo runtime tests.

### Explicit bounded key read

`typed.find(Model::table()?, Model::id()?, &id)?` returns `Option<Model>`.
The key must be a mapped non-Binary column in that table and must bind a present
Text value; result columns use the model's ordered representation metadata.
The wrapper renders only validated identifiers and one bound equality with LIMIT 2.
No match returns None; a second match is an error, not an arbitrary first result.
Actual SQLite BLOB storage is required for Binary results; NULL and empty remain
distinct, with the existing 4095-byte raw bound and normalized result budget.

This does not enable generic Database/Session Binary reads, predicates, joins,
updates or arbitrary SQL. The sole shared change is an additive metadata getter;
legacy execution bodies are byte-identical. Its source digest is reviewed, but
normal native proof and cold PostgreSQL proof gates are still required; runtime
checks and a matching manifest do not establish proof fit.

Typed UPDATE physical admission requires a single canonical INTEGER PRIMARY KEY
rowid alias. TEXT/INT keys, compound keys, DESC-indexed primary keys, duplicate
non-primary IDs and WITHOUT ROWID tables are rejected. Other UNIQUE indexes are
permitted. Metadata explicitly targets the public attached schema used by DML;
trigger table names are matched with ASCII NOCASE, like SQLite identifiers.
Mixed-case mutating-trigger and wrong-schema rejection tests verify unchanged
physical values after a separate reopen. No broader key-shape support is claimed.

## Explicit owned typed transaction (SQLite-first, experimental)

`let mut tx = typed.begin()?;` opens one connection with BEGIN IMMEDIATE. Its
`insert`, `update_with_key` and `find` reuse existing validated operations on that
connection, including reads of uncommitted writes. `commit(self)` and
`rollback(self)` consume the guard; Drop rolls back. Any operation error poisons
subsequent operations and commit even if caught. No raw SQL is exposed. Standalone
validation and transaction boundaries remain; standalone find stays nontransactional.
No nesting, savepoints, isolation-selection or concurrency guarantee is added.
Existing key/trigger/result limits apply. MySQL typed transaction composition is
deferred; individually atomic operations stay unchanged. PostgreSQL already has
owned shared Session/WriteSession begin/commit/rollback and callback transactions;
PG and shared traits are untouched.

One identical public SQLite app fixture covers two mutations with an intervening
read, commit, explicit rollback, caught second failure, Drop and decode rollback.
A separate process and physical SQL verify persisted state. Compile/runtime
evidence does not replace required conditional package proofs or hosted fit.

The success fixture seeds a row before BEGIN, then performs UPDATE, an intervening
read of the new value, and INSERT before commit. After an engine-triggered rollback,
Cargo explicit rollback matches SqliteSession by checking existing local active
state and succeeding if already ended. The native guard has no transaction-state
foreign contract in its audited surface: explicit rollback may return an error if
the engine already rolled back. The guard is consumed and its connection closes;
poison still rejects further operations and commit. No additional ABI or premise
is introduced to hide this difference.
