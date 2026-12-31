# Opt-in typed SQLite INSERT

Provisional target //native/sqlite:pack_sqlite_typed exports TypedSqlite::open(path)
and insert<M: Model>(Insert<M>) -> Result<M,String>. It accepts plain validated
INSERT descriptors in the public schema, mapped to the opened file's main schema.
Inputs come from the existing model builder, not caller-created SQL/descriptors.
Omitted defaults and generated IDs use SQLite RETURNING. AFTER-trigger final-row
readback is not promised. Generic Binary reads/predicates, joins, preload, bulk and upsert
remain unsupported by this explicit slice; legacy Database dispatch is unchanged.

Both SQLite targets now share one sqlite_c image. The original shim is a byte-identical prefix plus two BLOB operations; its reviewed digest is the sole change among the original 107 proof inputs. The private driver includes the same implementation. Shared model sources and old ten Rust foreign contracts remain unchanged. The fresh consumer links both public SQLite packages and performs ordinary model reads alongside typed inserts, with a second independent verify process.

Local pinned3237 bodies/export/object/imports/link and real SQLite runtime passed
through adjusted module wiring. Actual Bazel package analysis and its full library
and consumer conditional verdict remain required; Bazel was unavailable locally.
No C or SQL semantics are claimed proved. The combined consumer declares twenty allowed premises: ten legacy operations,
eight typed-boundary operations, and two explicit BLOB operations.

The mandatory owner branch lane is sqlite/native-typed-* in Check. Its separate workflow reuses the package hard guard (12 GiB RAM, 16 GiB swap, 3900 seconds), authenticated model cache and no-cold-theorem monitoring. The canonical inner command is scripts/native-sqlite-typed-package. Missing or stale source/tree/inventory/coverage receipts and mismatched actual premises fail closed. The declared twenty-premise allowlist is not evidence a conditional verdict passed; hosted analysis and full proof remain pending.

The explicit find(table, mapped_key, value) operation reads one model using a
present non-Binary key. LIMIT 2 rejects duplicate matches; absent matches return
None. Ordered model formats require physical BLOB storage for Binary results.
It does not add shared generic execution hooks or enable Binary predicates.
The same consumer must check typed reads in its independent verify process.


Explicit typed Binary UPDATE (experimental):
`update_with_key(Model::update(Model::id()?, &id)?.set(...)? , Model::id()?)`
returns `Result<Option<Model>, String>`. Only one canonical non-Binary Id equality
is admitted. Key mutation, additional guards/scopes, static expressions and version
increments are rejected; this is not an optimistic-write or upsert API. Stable,
trigger-free schema is required. MySQL locks the actual key before mutation and
uses current per-column reads through model decode in that same transaction;
no-op changes still return the matched model. SQLite uses bounded UPDATE RETURNING
and rolls back cardinality/decode failure. Both decode before commit; a valid
missing key returns None. Shared model/legacy query bodies and foreign contracts
are unchanged. Exact owner branch mysql/native-typed-binary-update requires both
existing native package gates, shared create/update/reopen fixture, physical
storage checks and existing Cargo checks under unchanged caps. Actual MySQL
runtime and new formal-package fit remain pending; local SQLite and compilation
evidence does not establish them. No arbitrary predicates, version updates,
upsert conflict emulation or generated-key changes are introduced.

SQLite UPDATE admission requires a real single INTEGER PRIMARY KEY rowid alias:
INT/TEXT, compound, DESC-indexed and WITHOUT ROWID keys are rejected. Metadata uses
the same explicit main schema as DML; trigger table names use ASCII NOCASE matching.
Rejected mixed-case trigger/key schemas are checked unchanged after physical reopen
through the required conditional consumer.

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
