# Experimental SQLite runtime adapter

Linux/macOS Rust-compatibility implementation of the existing `pack_db` Database,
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


Typed Binary scope: ordinary `Database::all` / `Session::all` on `Select` and
single-record insert/update/delete now use explicit parameter provenance and
expected result formats. SQLite binds Binary as BLOB (including empty BLOB),
retains SQL NULL separately, and checks actual SQLite BLOB column storage before
normalizing bytes for the existing Binary decoder. Text is never classified by
its contents; a Text value beginning with `\x` remains Text. macOS links the
system sqlite3 library; Linux retains its existing libsqlite3.so.0 link.

Other query families (raw typed Query fetch, optional, projections, joins,
preloads, aggregates, streaming and bulk writes) retain their previous Binary
rejection unless separately implemented. MySQL remains fail-closed for Binary.
Static unbound Binary expressions remain unsupported. This is not blanket BLOB
support for every public query family. Native BLOB operations add two narrow
trusted foreign contracts to the original ten; runtime checks and native bodies
compilation do not establish the new twelve-premise conditional theorem. Normal
native proof gates remain required.

The native fresh-package consumer imports the same checked-in BLOB assertion
source used by the Cargo test. Its original consumer file still persists across
create/verify processes; the BLOB fixture uses a separate temporary file and
reopens it inside each check. These establish distinct persistence checks, not a
cross-process BLOB persistence theorem. The generated main/blob sibling layout
has not yet passed local Bazel package analysis. Pinned native bodies/link and
explicitly unproved runtime diagnostics are separate from conditional verification.

Binary predicates in the typed SQLite path are limited to equality, comparisons,
IN, NULL checks and boolean composition. The capability does not enable
PostgreSQL-only expressions or Binary subqueries/cursors. Legacy non-Binary
query families use their original callback without reconstructing typed Text
payloads. Both drivers count normalized RawRows bytes against the same 1 MiB
limit and reject oversized BLOB copying before allocation/hex expansion.
