Experimental public target :pack_mysql_typed exports TypedMysql.open(port).
insert_with_key(Insert<M>,Column<M,Id>). Only canonical explicit literal-id keys
on an actual single-column InnoDB PRIMARY KEY are admitted. No RETURNING, generated-ID support or new ABI. Same-transaction scalar readback decodes
before commit; failures roll back. Trigger-free metadata and exact caller-id readback are required; concurrent DDL
is unsupported.
Both old/new libraries share :registry; exact two raw wrappers moved there, private
harness includes it once. Old9 signatures and shared model sources are unchanged.
Declared20 combined premises are an allowlist, not a passed formal verdict.
Compiler/link diagnostics passed; package analysis/proof/runtime remain pending.
Exact owner branches mysql/native-typed-insert and mysql/native-typed-key-read use the unchanged existing main guard
and requires its nested typed receipt. No extra jobs/caps/unproved fallback.

Corrective admission requires an actual signed BIGINT id column (VARCHAR and
unsigned keys are unsupported), port >0, and SQL <=8192 bytes. Nullable Text in
the native wrapper uses a same-transaction keyed IS NULL probe, then the unchanged
strict scalar operation only for a non-NULL cell; no old ABI status is widened.
The mixed fixture checks Binary and Text NULL/empty/default independently.

find(Table<M>, Column<M,Id>, &Id) performs a bounded current row-lock probe, then
current locking scalar/NULL reads of every field before model decode and rollback.
Only a validated zero-row probe returns None. Metadata/transport/decode errors do
not become missing. The existing mn_rows contract is now used in this namespace;
there are no new foreign signatures. The separate verification process checks
real typed model lookup, missing and error distinctions when the full gate runs.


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
