# Experimental MySQL shared-trait subset

Opt-in Linux Connector/C client and constrained `pack_db` adapter. It has no
third-party Rust dependencies, package publication or default workspace integration.
The unsafe Rust/C/Connector-C boundary is runtime-tested, not proved. This is not
a complete or production-configurable backend.

## Setup and validation

Install official MariaDB Connector/C development headers and matching
`libmariadb.so.3`, then identify their directories:

```sh
export MYSQL_INCLUDE_DIR=/path/to/include/mariadb
export MYSQL_LIB_DIR=/path/to/lib
export LD_LIBRARY_PATH="$MYSQL_LIB_DIR${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
python3 experiments/mysql/check.py
```

Requires a C compiler/ar, Rust/Cargo, Python and Docker. Cargo compilation does not
download or install system packages. The check creates a disposable official MySQL
container pinned by digest, with an ephemeral IPv4 loopback port, empty root
password and synthetic `public` database. It removes the container and volume.
Docker may download the pinned image. Never point the fixture at user data.

The check copies the focused tests into a fresh external Cargo consumer importing
`pack_db` and `pack_mysql_client` by local path. Strict Clippy and C warnings are
errors. Real-engine checks cover prepared sentinels/NULL/metacharacters, typed
create/read/update/delete, no-op update, rollback, committed-row reopening,
parameter-count failure, rejected transaction DDL, unsupported plans and nonunique
key cardinality. No external database service is required.

## Typed API and capabilities

Use `pack_mysql_client::Mysql::open(port)` with the shared `Database`, `Session`
and `WriteSession` traits. Portable model/operation functions retain their existing
generic trait bounds; concrete backend setup and reviewed bootstrap SQL differ.
The shared dialect explicitly names MySQL.

Supported typed writes require a non-NULL caller-supplied column named `id`.
Insert reads the actual row back by that ID on the same owned transaction,
including database defaults for other omitted fields. Simple ID-equality
update/delete lock and check at most two existing rows before execution. No-op
updates return the actual row independently of MySQL changed-row counts. Delete
returns the actual row locked before deletion. Multiple matches poison the
transaction, and commit is denied.

Shared `WriteStatement` exposes neutral `WriteDescriptor` metadata for the plain
validated subset: kind, table/projection names, assignments and equality scope.
Its descriptor field remains private with an immutable getter, so callers cannot
inject forged metadata. This is not another builder DSL. Missing metadata means
unsupported options, never permission to parse SQL. MySQL-specific identifiers,
placeholders, caller-ID policy and locked result retrieval live in `src/plan.rs`.
No PostgreSQL SQL is rewritten; no RETURNING rows are fabricated from bindings.
Existing PostgreSQL/SQLite SQL and binding paths remain unchanged.

Unsupported before execution: missing caller ID, auto-ID-only/DEFAULT VALUES inserts,
association-source inserts, conflict/upsert, arbitrary guards, unowned or arbitrarily
scoped versioned deletes, resets,
updated-at behavior and compound/alternative keys. Typed reads currently support
scalar eq/gt/lt predicates, AND/OR groups, nonnullable cursors and ordinary
ASC/DESC ordering in `Select`; other generated forms reject explicitly.
ID/scalar-integer and bounded bool/UTF8/NULL models are tested; UUID/time/array
normalization and general Unicode/collation semantics are not established. The default adapter has no SavepointSession capability. Savepoints require the
explicit Cargo `savepoints` feature or the [native opt-in target](native/savepoints/README.md)
`//experiments/mysql/native/savepoints:pack_mysql_native` instead of the default
native target. Pools, streaming and common error categories remain unsupported.

Bootstrap uses trusted administrative SQL outside transactions. No schema renderer
or `MigrationSession` is exposed. MySQL DDL implicitly commits, so single-DDL
atomicity must not be presented as PostgreSQL/SQLite migration-batch/ledger rollback.
See [the MySQL migration design boundary](../../examples/native-noteslite/MYSQL-DESIGN.md).

## Ownership and error behavior

Rust owns opaque handles; Connector/C structures stay in C built against official
headers. Rust does not guess their layout. Statements finalize before borrowed
parameter bytes expire, and results copy into bounded owned buffers (1MiB total,
64 fields/rows). Connections cannot cross threads. Parameters use positional `?`
slots without interpolation. Raw SQL remains trusted application/administrative
code; these interfaces are not arbitrary-SQL safety filters.

Fixture configuration is IPv4 loopback, database `public`, root/empty password and
a five-second connect timeout. Authentication/TLS are delegated to Connector/C;
production credential/TLS options require a separate change. Errors expose coarse
status categories without SQL/value text.

Low-level transaction writes admit only INSERT/UPDATE/DELETE as their first
whitespace-separated keyword. DDL, CALL, leading comments and transaction control
fail closed. Operation failures poison later writes/commit; unfinished work rolls
back on drop. Framework control uses fixed literals through Connector/C because
START TRANSACTION cannot use the server prepared-statement path. Only InnoDB
transactional DML is covered; nontransactional tables and administration are outside
this contract. Direct `Connection` operations are trusted administrative escape
hatches, not the shared Session API.

## Native boundary and remaining gates

No native MySQL BUILD target, image, foreign contracts or theorem is included.
Connector/C needs new narrow contracts for ownership, binding lifetime, returned
length/status and transaction state; SQLite foreign premises cannot stand in for
MySQL semantics. C/runtime acceptance does not prove C, MySQL or SQL semantics.

This increment changes shared model source, exports and the closed dialect enum.
The basic Select renderer remains shared because sealed query interfaces select
the dialect internally. Existing exact-input/native proof verdicts do not cover
these changed bytes. Existing native manifests remain unchanged and reject the
new input scope. A reviewed digest/scope update plus genuine normal proof and
linked-consumer gates remains required; hash refresh alone is not verification.
No proof policy, workflow or trusted premise is weakened.

Before normal integration, freeze reviewed source, obtain full configured graph
analysis for model/db/Notes/native SQLite and the actual package consumer, then
coordinate existing model/db proofs, Notes/live PostgreSQL and SQLite package
acceptance. Preserve resource/cache guards and record exact compiler/source
identity. Native MySQL acceptance is a subsequent distinct milestone.


## Version-checked updates and atomic history

The neutral descriptor now carries an optional validated increment column. MySQL
accepts only id plus that expected-version equality for this extension; extra
scope/guards remain unsupported rather than being dropped. It locks a real row
matching every mutation predicate. A miss performs no mutation; the existing
shared checked-write lookup uses a scoped SELECT1 LIMIT1 probe to distinguish
Conflict from Missing without admitting EXISTS/subqueries into the native guard.
A matched version is parsed as canonical Id, checked for overflow, and its bound
successor is assigned. No changed-row count is used and no row is fabricated.
Stale expected MAX remains Conflict; a matching MAX fails/poisons before mutation.
Versioned delete, arbitrary guards, automatic timestamps and compound scopes are
not enabled by this increment.

The same portable ticket_edits function performs one versioned update and one
history insert in a single application DML transaction. A stale edit leaves both
unchanged; a forced duplicate-history failure rolls back payload/version and
history together. The fresh public Cargo consumer verifies all three real engines
again after process reopen. Bootstrap DDL/MAX seed is separate trusted setup;
MySQL's nontransactional DDL is not presented as migration atomicity. The native
proof-enabled package imports this same exported source through generated siblings.
Runtime/diagnostic success does not establish its conditional native theorem.

Only guarded-miss classification in the shared write lookup uses the current
locking existence probe. Ordinary Database.exists/Session.exists remain nonlocking
consistent reads, including normal REPEATABLE-READ snapshot behavior. The internal
write probe retains record/range locks until transaction finish; it prevents an old
snapshot from classifying a committed deletion as Conflict. Native raw locking SQL
remains disallowed except for that exact bounded framework-probe shape. No public
hook, global isolation change, C ABI change or new foreign premise is introduced.

## Bounded bool, UTF8 and NULL

Typed SQL bool encoding is now canonical 1/0; arbitrary text and JSON booleans are
not rewritten. The common scalar fixture verifies nullable booleans, bounded UTF8
text/empty, omitted defaults and explicit NULL on all three engines. MySQL emits
literal SQL NULL only for validated assignment None, retaining zero-byte Some
bindings. The version placeholder remains distinct from user NULL and is populated
before execution; the final plan rejects leftover None or parameter-count mismatch.
Native raw None binding remains Unsupported, without an ABI flag/sentinel change.

Connections explicitly set utf8mb4 through official Connector/C before publication,
closing on failure. The C implementation remains trusted; its signatures and eight
foreign premises are unchanged. No arbitrary binary/normalization/collation,
decimal/time or generated-key guarantee is added. See the portable parity guide
for the shared fixture and native package gate.

## Explicit raw BLOB driver experiment

`Connection::execute_raw` accepts owned `RawParam::Text` or `RawParam::Blob`,
including distinct NULL and present empty values. `blob_scalar` returns exactly
one raw BLOB column/row (SQL NULL is None); missing/multiple rows or TEXT metadata
are errors. It requires both a supported BLOB type and charset 63, not a binary
flag or byte-prefix heuristic. VARBINARY/BINARY support is not claimed. Raw input
and output are bounded at 4095 bytes, with no hex normalization. SQL is trusted
caller-owned driver SQL. `Transaction::execute_raw` retains existing DML-only
poison/rollback behavior. This does not enable model Binary or change shared APIs.

The focused `examples/raw_blob.rs` consumer passed against MySQL 8.4.13 in separate
create/verify processes, also as a fresh external path-dependency consumer. Checks
include arbitrary NUL/ff bytes, empty versus NULL, TEXT prefix preservation,
TEXT-collation metadata rejection, oversized input/result, rollback and independent
HEX/OCTET_LENGTH/schema checks. All three existing engine tests passed. Client:
official Debian MariaDB Connector/C 10.11.19 with pinned Rust 1.100.1.

A separate std-only native harness has a bounded theorem, typing and conditional
verdict with ten actual premises (eight existing foreign operations and two BLOB
operations). C and SQL semantics remain trusted. Native engine execution and its
combined CI receipt remain pending. The existing main phase invokes this harness
after its original acceptance succeeds, within unchanged 12 GiB/16 GiB swap/3900s
bounds; scalars and generated phases are unchanged. No success receipt is accepted
until the normal conditional verdict and independent create/verify executions pass.
Local Clippy and native amd64 runtime were unavailable; automatic approval review
rejected installing Clippy and downloading another runtime image. No retry occurred.

Runtime provenance: official MySQL image digest
`sha256:40cbe63f35f4ebcf8261d4bf3eceabce8a7d0043fef38b36315206a0c91a60ea`
(reported server 8.4.13), official Rust image digest
`sha256:ee8a3230f0354f37138a93947f3e75893448215e160623e125340aa2da114b1d`,
and Debian `libmariadb-dev`/`libmariadb3` version `1:10.11.19-0+deb12u1`.
The raw example expects a fresh synthetic `public` database on loopback port 3306;
run `cargo run --example raw_blob -- create`, then a separate invocation with
`verify`. It is not a test against an existing application database.

## Explicit keyed typed INSERT (experimental)

`TypedMysql::open(port)?.insert_with_key(change, Model::id()?)` accepts the existing
model builder plus an explicit `Column<M,Id>`. This extra key argument differs
from SQLite. Only present canonical Id assignments to literal `id`, plain inserts,
and actual single-column InnoDB PRIMARY KEY tables are supported. Prepared
information_schema queries check engine and key before writing; the shared table
metadata getter does not prove uniqueness. Tables must be trigger-free (checked before writing), and schema must remain stable;
concurrent DDL is outside this experiment. Returned key bytes must exactly match
the canonical caller Id before decoding or commit.

There is no RETURNING rewrite. One owned transaction inserts once, reads each
ordered column by the same key while its inserted row stays locked, decodes the
model, then commits. Any readback/decode failure rolls back. Existing scalar/BLOB
operations require exactly one row. Caps: 16 non-NULL bindings, Text8192, raw
Binary4095, existing normalized row budget. Both native packages share one C
registry. No ABI or shared generic execution hooks change. Generated IDs, arbitrary
UNIQUE targets, bulk/upsert/update remain unsupported.

Cargo check --tests passed with existing Linux dependencies; native compiler/link
diagnostics passed. The P10c runtime and actual 20-premise package verdict remain pending. Earlier
automatic review denied a new local apt dependency download; no retry or
workaround occurred. Normal fresh Cargo checking includes the new fixture. Exact
owner branches mysql/native-typed-insert and mysql/native-typed-key-read append native package/cache/
20-premise/create/verify/physical/rollback acceptance to the existing main guard.
Aggregate requires a fifth nested receipt there; old routes still require four.
All old phases and 12GiB/16GiB-swap/3900s limits remain; proof fit is unmeasured.

Corrective admission requires an actual signed BIGINT id column (VARCHAR and
unsigned keys are unsupported), port >0, and SQL <=8192 bytes. Nullable Text in
the native wrapper uses a same-transaction keyed IS NULL probe, then the unchanged
strict scalar operation only for a non-NULL cell; no old ABI status is widened.
The mixed fixture checks Binary and Text NULL/empty/default independently.


## Explicit keyed typed read (experimental)

`TypedMysql::open(port)?.find(Model::table()?, Model::id()?, &id)` returns
`Result<Option<Model>, String>` using the same model and key metadata as insert.
It admits only a canonical Id on an actual signed BIGINT single-column InnoDB
primary key named `id`, in the public schema, with no triggers or concurrent DDL.
A bounded `LIMIT 2 FOR UPDATE` row probe validates the actual key before reading
any field. Only a successful zero-row probe returns `None`; schema, transport,
cardinality and decoding failures return errors. Every column and native NULL
probe is also a current locking read in that same owned transaction, followed by
rollback to release the read lock. It does not rely on the default isolation level.

The fresh native consumer reads models in a separate verification process,
including Binary raw/empty/NULL, prefix-like Text, and nullable Text NULL/empty/
default. It retains ordinary public reads and insert rollback checks. The Cargo
fixture additionally pauses its custom model decoder to require a peer writer to
wait until find releases the lock. Local engine execution of this new read slice
was not performed because the earlier dependency installation was denied; no
retry or workaround was used. Existing-tooling Cargo/native compile checks are
separate from runtime and formal evidence. The normal exact-owner native gate
requires the new read assertions, exact source receipts, and all 20 actual used
foreign premises; its proof/resource fit remains pending. No new C ABI, shared
model sources or legacy generic execution paths change. Arbitrary predicates,
joins, generated keys and typed update/delete are outside this read API.

The exact-owner native acceptance also requires the Cargo public-find writer-lock
regression against the same disposable engine, using separate `cargo_typed_*`
tables so native assertions remain independent. It refuses missing or non-1.100.1
Rust/Cargo and runs offline; it never installs a toolchain or falls back. Its
120-second subprocess timeout is inside the unchanged 3900-second aggregate
budget. This check has not run locally and remains required before merge:

```sh
MYSQL_TEST_PORT=<disposable-port> cargo test --offline --manifest-path experiments/mysql/Cargo.toml --test typed_insert -- --exact explicit_key_defaults_binary_readback_and_rollback
```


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

## Owned typed transaction (experimental)
`typed.begin()` owns one thread-affine connection. insert_with_key/update_with_key/
find reuse per-table InnoDB, signed BIGINT primary-key and trigger-free checks.
Current locking reads and decode stay on that connection. Commit/rollback consume
the guard; Drop rolls back. Poison precedes every operation and clears only after
operation AND refreshed state succeed. No raw SQL, nesting, savepoints, isolation
selection or concurrent DDL guarantee is added.

One new typed-only premise tx_boundary::mn_tx_active returns1active/0inactive/2error.
Its bounded contract does not prove C/SQL semantics. Trusted C disables reconnect,
finalizes the previous owned statement/reset metadata, runs constant DO 0 through
normal OK parsing, then checks SERVER_STATUS_IN_TRANS. mysql_ping does NOT refresh
that cached flag in Connector/C. Source audit: MariaDB Connector/C3.3 mariadb_lib.c
mysql_ping/ma_simple_command/mthd_my_send_cmd/ma_net_safe_read versus
mthd_my_read_query_result/ma_read_ok_packet; MySQL8.4.13 sql_do.cc and sql_parse.cc
SQLCOM_DO has no implicit-commit flag; constant0 has no tables/functions.
https://github.com/mariadb-corporation/mariadb-connector-c/blob/3.3/libmariadb/mariadb_lib.c
https://github.com/mysql/mysql-server/blob/mysql-8.4.13/sql/sql_do.cc
https://github.com/mysql/mysql-server/blob/mysql-8.4.13/sql/sql_parse.cc
Old9 contracts/raw10 consumer unchanged; typed conditional acceptance audits21.

Shared public Cargo/native app uses seeded UPDATE/read/INSERT commit, explicit
rollback, duplicate/decode failure poison and Drop. NativeIDs1..4/Cargo11..14 avoid
interference. Required existing hosted gate checks real state transitions, stale
status, KILL/no reconnect/uncommitted rollback, separate-process model reopen and
physicalSQL. Local stubs/compile are NOT real engine/formal passes; those remain
normalCI pending. Existing12GiB/16GiBswap/3900aggregate/legacy3roots unchanged.

Compare-only versioned DELETE admits exactly id, a canonical Id owner and the
builder-declared lock version. It retains all predicates in the locking match and
mutation; MAX is accepted without incrementing. Existing owner-scoped current
classification returns Conflict for a stale matching owner and Missing for wrong
owner or missing identity. See the independent
[acceptance scope](../../examples/portable-db/PARITY.md#compare-only-owned-version-delete).
MySQL runtime and full conditional proof acceptance of this new slice remain pending.

Count-only plain `insert_all` is experimental: homogeneous multi-row structural
chunks, public schema, canonical explicit IDs and at most 16 bindings/8192 SQL
bytes. A live transaction-held table metadata lock precedes InnoDB/no-trigger checks;
complete catalog visibility and SELECT privilege are required. External DDL waits
until transaction end. See the
[bulk scope and pending acceptance](../../examples/portable-db/PARITY.md#mysql-plain-multi-row-count-only-insert).
Native consumers opt into `//experiments/mysql/native/bulk:pack_mysql_native`;
default native foreign imports and generated-key paths remain unchanged.
