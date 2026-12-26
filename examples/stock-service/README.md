# Concurrent stock reservations

A small loopback service with two HTTP workers, typed JSON, atomic stock/reservation/
audit writes, health checks and cooperative drain. It uses only the public pack_config, pack_db,
pack_http, pack_http_server and pack_log APIs. No Notes/Dispatch routing or DB library
implementation is changed. Independent research preview: synthetic disposable data,
loopback trust authentication only; no production/TLS claim.

## Run the complete acceptance

With stable Rust, Python 3, Docker (Linux amd64) and enough disk for the pinned images:

```sh
scripts/stock-service
```

This builds the actual Cargo executable offline, creates a fresh PostgreSQL 16 cluster
and restricted application role in an isolated network-none container namespace,
runs real loopback clients and independent SQL checks, then deletes the containers.
No host port is published, and no existing database is used. Docker may download the
repository-pinned PostgreSQL/Python images. All values are synthetic; no password is
needed or logged. The schema/role setup is [schema.sql](schema.sql), kept separate
from the serving role. Each run starts with 100 units and an empty reservation ledger.

To test a native executable through exactly the same entry point:

```sh
scripts/rattle stock-service /tmp/stock-service
scripts/stock-service /tmp/stock-service
```

The first command uses the pinned compiler's normal proof-enabled mode. The normal
Bazel target is `//examples/stock-service:stock_service`, also included in the existing
native package build and acceptance gate. See the evidence boundary below.

For manual use, provision schema.sql in a **disposable local** database named pack,
then run `cargo run --offline -p pack-stock-service -- 8080`. STOCK_DB_PORT defaults
to 5432 and must be a positive u16. The DB and HTTP listeners are restricted to IPv4
loopback by the existing public APIs. The service does not provision or migrate a
user's database. `Ready 127.0.0.1:<port>` means the HTTP listener is bound; use /ready
for database readiness. Port 0 selects an OS-assigned HTTP port.

[pack_config](../../crates/config) resolves both ports before creating workers or
binding. The positional HTTP port overrides STOCK_HTTP_PORT. Environment variables
override the optional dedicated file named by STOCK_CONFIG_FILE. The defaults
are HTTP 0 and DB 5432. A bad file or invalid winning value exits 2 without printing
the input. To exercise startup without contacting PostgreSQL, use only GET /live
and POST /stop on the printed address.

```sh
file=$(mktemp)
printf 'STOCK_HTTP_PORT=0\nSTOCK_DB_PORT=5432\n' > "$file"
STOCK_CONFIG_FILE="$file" cargo run --offline -p pack-stock-service
```


| Request | Behavior |
| --- | --- |
| GET /live | DB-independent 200; no transaction. |
| GET /ready | Check the stock row and both ledger tables in one short transaction; 503 if unavailable. |
| GET /inventory | Current available units. |
| GET /reservations | Latest five reservations in descending ID order. |
| POST /reservations | Content-Type application/json, body `{"units":2}`; units must be an integer 1..5. Returns 201 with reservation ID and remaining stock after commit. |
| POST /stop | Finish the stop response, close admission and cooperatively drain active work. |

Malformed JSON is 400, missing/unsupported media type is 415, invalid schema/range or
duplicate members is 422, and the explicit 128-byte JSON cap is 413. This single numeric
member schema rejects commas/duplicates without a second JSON parser, following the
existing narrow-schema example; it is not a generic JSON duplicate-key validator.
A stock shortage or confirmed rejected-and-rolled-back write is 409. Begin failures
are 503. Commit and rollback failures have distinct fixed reconciliation labels;
the service never retries a write and never claims rollback when rollback failed.
All SQL is static, with values bound separately. Unknown commit outcomes need manual
reconciliation; there is no idempotency/retry protocol in this small example.

## What each worker owns

The existing Postgres handle is connection settings, not a live socket or a pool.
Each worker owns its settings and at most one actual PgTransaction lease, from begin
through commit/rollback. It has no idle persistent DB connection. At most two app DB
connections can be in use at once; the HTTP worker count bounds them. Pending leases
close on drop, including context cleanup. Health and data requests share the workers,
so both workers occupied with DB work can delay a health request. No DB mutex is held
across requests, and no transaction/socket is shared between workers.

Persistent per-worker connections would need a new public owned idle-session API with
transaction begin/finish/reset and poisoned-session handling. That is a separate DB
interface milestone; this example does not fake persistence with a long transaction.
See the [audit and plan](../../docs/plans/http-postgres-service.md).

HTTP limits are explicit: two workers, 8192-byte heads, 256-byte wire bodies, 1024-byte
responses, eight requests per connection, 64 accepted connections, two-second socket
operations, ten-second elapsed requests and ten-millisecond admission polling. Result
sets are capped at one or five rows. The DB driver has its existing three-second I/O
limits and writes set a two-second lock timeout. HTTP elapsed limits cannot interrupt
synchronous DB calls; active operations/destructors must finish cooperatively. A commit
can finish after the HTTP deadline, even when its response is lost. Drain closes the
listener before waiting for the active handler and cannot preempt it.

Every dispatched response has a generated X-Request-Id. Bounded structured logs record
only that ID, worker number, static outcome and process-relative time. Headers, request
bodies/targets, SQL, bound values and DB/server text are omitted. The shared 32768-byte
buffer counts dropped records and prints after drain; it is not durable/live logging.
Final counters report active/peak leases and dropped contexts. Parser-level rejections
happen before middleware and do not receive an application request ID.

## Evidence and limits

The harness independently holds a stock row lock, observes two actual application
backends for simultaneous writers, checks liveness while one waits, then verifies
both commits in SQL. An admin-installed audit trigger rejects a real write: stock and
both ledger counts remain unchanged, and a later request succeeds. Suspending only
this disposable postmaster tests unavailable readiness/write responses, DB-independent
liveness and recovery without replay. Stop during another blocked write closes the
listener before lock release; the active transaction/response finishes, buffered work
is not dispatched, contexts drop and no app backends remain. Response IDs match redacted
structured records. No sleeps substitute for observing the DB wait state.

Local evidence is runtime/integration evidence, not a proof of HTTP/SQL, transaction,
scheduling or drain behavior. The complete DB application's normal proof-enabled
native gate is not claimed locally: the unchanged model theorem previously exceeded
this cloud's 16 GiB cap. Explicitly unproved native builds are labelled as such, and
normal hosted proof gates remain required before merge. TLS, arbitrary streaming,
HTTP/2, persistent pooling and production deployment remain outside this example.
