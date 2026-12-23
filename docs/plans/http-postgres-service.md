# Concurrent stock reservation service

Base: b7af68355a6f344496c41a8346e53877a12dc0a8. Separate local HTTP example branch;
no publishing before parent checkpoints, no denied credential retry, no DB library
or active PostgreSQL worktree changes.

## API/lifecycle audit and decision

serve_concurrent consumes handler/context pairs, starts fixed owned workers, serializes
nonblocking admission, stops future dispatch, closes the listener and joins workers.
Synchronous DB calls/handlers/destructors must finish cooperatively; HTTP deadlines
cannot preempt them. Contexts are dropped before return, including startup failure.

Postgres is a borrowed connection-settings handle, NOT a socket/pool. begin opens a
new connection and PgTransaction owns it. Session commit/rollback consumes it; closing
an unfinished transaction discards pending work. The public API exposes no reusable
idle session. This example therefore owns at most one on-demand transaction lease per
worker, including commit/rollback, and no idle DB connections. It does not pretend to
provide persistent worker sessions. If persistent connections are required, a future
compatible DB API needs an owned connect/session handle with begin/finish/reset and
an explicit poisoned-session state; that is deliberately not implemented here.

The public driver has fixed three-second operation I/O limits and a configurable
transaction-local lock timeout below that. Commit failure can have an unknown outcome;
rollback failure must not be labelled a successful rollback. No automatic retries.
Only loopback trust authentication is supported. Keep this disposable and synthetic.

## Small coherent slice

Two worker contexts each own a settings handle and an optional actual PgTransaction
lease. POST /reservations accepts one typed integer units (1..5) using the existing
JSON parser/schema. One transaction conditionally decrements stock, inserts a
reservation, and appends an audit row. All SQL is static with separate bound values.
GET /inventory and a five-row /reservations page bound reads. /live is DB-independent;
/ready verifies the schema/row through a short transaction. POST /stop requests drain.
Add only the missing HTTP 503 status and Dispatch's HTTP status mapping.

Return fixed error labels with request IDs; omit request data, SQL, DB/server text
and credentials from bounded structured logs. Record static transaction outcomes,
worker IDs, context drop and active/peak lease counts. Explicit bounds: two DB leases,
HTTP head/body/response/request/connection caps, bounded result rows, bounded log bytes.

## Real acceptance, via scripts/stock-service

Use a disposable network-none namespace, PostgreSQL 16 on its private loopback,
synthetic restricted app role/schema and no published ports. Build/run the actual
service executable, with the same entry point accepting a supplied native binary.
Hold a row lock independently: verify liveness while one write waits, then two
independent clients/two actual app backends and at most two owned leases. Release
and verify both commits independently in SQL. Reject malformed/typed/media input.
Inject an audit write failure from the admin harness; verify stock/reservation/audit
all unchanged, remove the injection and verify a later write succeeds. Stop/restart
Postgres: live remains healthy, ready/write report unavailable, then readiness recovers.
Stop while a write is blocked, observe listener closure before release, finish that
transaction/response, reject buffered future work and verify zero app backends and
two dropped contexts. Correlate response IDs with redacted structured logs.

Preserve existing hosted proof gates and add the app to the normal native package
build/acceptance path. Focus local checks on the new app, affected wire package and
real integration. Do not repeat the known huge model proof in this 16 GiB cloud;
label explicitly unproved native runtime evidence separately from proof evidence.

## Local evidence checkpoint

Observed on the final source: generated projections/format checks and shell syntax
passed; workspace/all-target Clippy passed; all 12 wire unit tests passed. The fresh
proof-enabled wire pipeline built and ran. `scripts/stock-service` passed with the
Cargo executable and with a separate public-library native consumer executable.
The complete DB native build was explicitly unproved; the repository app BUILD and
normal package gate retain their proof-enabled default. The previously measured
unchanged model theorem's 16 GiB resource failure was not needlessly rerun, and no
complete-service proof success is claimed.

The native entry-point run completed 21 requests: active=0, peak=2, contexts=2 at
drain. Independent final SQL found 94 available units, five reservations and five
audit rows, with no app backends left. Twenty-one response IDs matched twenty-one
redacted records from workers 0 and 1. It observed the actual two waiting PostgreSQL
sessions, confirmed a rejected audit rolled back both preceding writes, tested
stock shortage without a write, and recovered after suspending/resuming only the
owned disposable postmaster. The listener closed while the final transaction still
waited; release let it commit and finish its response, without buffered dispatch.

An initial Clippy oversized-error finding was fixed by keeping only static operation
categories, while preserving public begin/operation/rollback/commit distinctions.
No DB implementation files, active DB branches, hosted CI checks or Mac builds were
touched. Full hosted proof gates and parent checkpoint integration remain pending;
this branch is not published. Persistent idle worker sessions remain the documented
public API gap. A minimal compatible future shape is Postgres::connect returning an
owned PgConnection with transaction(&mut self, callback) and explicit reset/poison
semantics; the existing connection-factory Database API can remain unchanged.
