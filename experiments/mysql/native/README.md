# Generated-key metadata extension (unverified runtime candidate)

Current trusted surface is NINE named operations: the prior eight plus
mn_insert_metadata. Earlier eight-premise evidence below does not certify this
extension. It captures mysql_stmt_insert_id/affected_rows inside the SAME successful
prepared INSERT execution before another prepare; metadata is single-use, invalidated
by prepare/bind/control/error, and accepted only for one affected row and a positive
key <= i64::MAX. C remains trusted, not proved. The new contract states only status
and numeric bounds, not SQL identity or trigger semantics.

Native adapter requests metadata only from the explicit declared-generated-Id
structural descriptor, never from empty byte values or guessed connection state.
Explicit keys remain explicit. Metadata/readback errors poison the transaction and
roll back; generated IDs need not be contiguous/reused after rollback. Public native
consumer and diagnostic reuse generated_values.rs and bootstrap AUTO_INCREMENT plus
UNIQUE payload/default stamp. Runtime/Cargo fixture changes owned separately must be
combined before acceptance. Trigger behavior is limited to insert-side effects that
do not rewrite the returned parent row; no universal AFTER-trigger parity is claimed.

Focused pure C registry mocks passed immediate capture, one-shot consumption,
statement replacement, rollback/control invalidation, execute error, stale handle,
zero/unsigned-overflow keys, i64::MAX boundary and affected-row0/2 rejection. These
are NOT real-engine trigger/duplicate proofs. Disk33MB/VFS ENOSPC before engine
startup blocked fresh engine and native build/proof checks; no cleanup retry or
engine retry was performed. The added Rattle wrapper/new premise and full adapter
require focused theorem, actual native type/image checks and real engine fixtures
on the existing guarded hosted target; no passing proof/runtime claim is made.

# Experimental native shared MySQL Session

This candidate implements pack_db Database, Session and WriteSession using neutral
WriteDescriptor and the unchanged Cargo MySQL renderer. Shared contract and Cargo
adapter are untouched. Session mirrors Cargo ownership/poison behavior. Raw queries
support a constrained SELECT subset; control, DDL, multiple statements, comments,
functions and unsupported descriptors reject and poison. Only validated generated
DML plans reach writes. Errors poison later operations/commit; drop attempts
rollback before close. Migration atomicity, generated IDs, associations, savepoints
and locking extensions remain unsupported.

Baseline native sources derive from33fdd44. Original seven foreign signatures
mn_open/close/prepare/bind/execute/scalar/control remain unchanged. One explicit
eighth premise mn_rows is required for bounded owned multi-column copy. Its
contract bounds copied length only, not SQL semantics. C limits128rows,16columns,
8192bytes/cell,65536total; error copied=0. Rattle validates row/column/length bounds,
null tags and trailing bytes. C pointers remain behind monotonic owned registryIDs,
mutex and copied bind storage. Registry C, Connector/C, engine/platform are trusted.
No blanket axioms or transaction semantics are assumed as proved facts.

The earlier seven-premise verdict does NOT certify this changed shared adapter.
Updated exact boundary passed a tiny pinned theorem harness. Full shared adapter
has bodies/runtime evidence only; library typing/theorem and linked eight-premise
verdict remain pending a separate reviewed package/graph gate. run.py deliberately
stops before that full proof. Provisional BUILD is unanalysed: Bazel absent locally;
its source layout/public dependency imports still require actual package analysis.

With pinned RATTLE_HOME and official matching Connector/C MYSQL_INCLUDE_DIR and
MYSQL_LIB_DIR, run `python3 experiments/mysql/native/run.py --runtime-inputs-only`.
This builds shared consumer inputs; explicit pinned --unproved diagnostic linking
is runtime-only, never acceptance. Supply a disposable MySQL8.4 public database,
then run diagnostic binary PORT create and PORT verify in separate processes.
The target is experimental source, not a published adapter or supported proof API.

Focused checks passed: strict C compilation; native bodies/export/object/imports/
image; real explicit-ID typed CRUD, no-op update, rollback, raw COMMIT rejection,
duplicate-key error followed by operation/commit rejection, process-reopen single
row7/value11. Narrow boundary theorem passed with Auto. No shared full theorem,
hosted execution, push, registry publication or release occurred.

Public package candidate: `:pack_mysql_native`; external typed consumer and exact
commands are documented in examples/native-mysql-consumer/README.md. This target
reuses source through generated labels; no additional proof status is implied.
