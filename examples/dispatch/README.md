# Dispatch

Run a small issue tracker on a real Rattle HTTP server and PostgreSQL. Move a ticket, replay a stale update and follow its history down to the bytes on the wire.

From the repository root with the [showcase prerequisites](../../README.md#see-it-work), choose a guided run or an interactive board.

```sh
scripts/showcase dispatch
scripts/showcase console
```

Both commands use PostgreSQL 16 by default. Run `PACK_POSTGRES_VERSION=17 scripts/showcase dispatch` for the guided run on PostgreSQL 17.

Each command builds the server with proof checking, runs [Dispatch’s migration command](src/schema.rs) against an empty database and starts a Python standard-library client on private loopback. No host ports are published. Use synthetic data. The database disappears when the session ends. The client container has a 15-minute lifetime.

The [three model declarations](src/store.rs) define record fields, decoder order and typed columns. Ticket and activity share a [mapped enum](../../docs/database.md#mapped-enums) called `TicketStatus`. The stored label `doing` maps to `TicketStatus::InProgress`. Forms, query inputs, writes and returned records use the same mapping. A separate `Priority` type keeps these two fields distinct at compile time. The initial migration keeps its original labels. Adding a variant requires a forward schema change before writers can use it. The `associations!` declaration pairs `Project::tickets` with `Ticket::owner` and `Ticket::activities` with `Activity::parent`. Both directions use the mapped foreign key. The [field write rules](../../docs/database.md#generated-and-insert-only-fields) mark owner keys `#[insert_only]`. Creating a ticket supplies its project ID. Updating a ticket can filter on that ID but cannot reassign it. PostgreSQL supplies project and ticket IDs, public UUIDs and event times through `#[generated]` fields. [`Project::tickets()?.insert_by_key(project)?`](../../docs/database.md#writing-through-a-has-many-association) uses a single INSERT … SELECT so a missing project cannot consume a ticket identity.

The compiled `--migration-status` command reports `pg_trgm` availability and lists pending steps. `--migrate` applies the [typed schema](src/schema.rs) with two references, a project index and a composite activity key. The [original SQL](src/migrations/001_dispatch.sql) pins the expected history. The command runs through the [shared database API](../../docs/database.md#schema-migrations). These commands exit before opening a listener. After reverting to version 3, [a scheduled batch](../../docs/database.md#scheduling-migration-batches) with `--migrate --from 3 --step 2` reinstalls versions 4 and 5. Use `--check-migrations` to require no pending versions before starting Dispatch. The HTTP service connects as `dispatch_app` and uses a [one-connection pool](../../docs/database.md#connection-pooling). After 60 seconds without a checkout, the pool closes the idle socket. The next request opens a new connection.

The [second migration](src/migrations/002_activity_time.sql) adds a nullable `occurred_at` before setting the default for new events. To exercise the upgrade, the harness installs version 1 with `--migrate-to 1`, seeds an old event, then runs `--migrate` twice. The restricted role writes only the ticket, version and status. A new event missing its generated time aborts the transaction.

The [third migration](src/migrations/003_public_id.sql) assigns a unique [UUID](../../docs/database.md#uuid-keys-and-relationships) to every ticket, including existing rows. Ticket JSON includes `public_id`. PostgreSQL generates it and the service preserves it through every move. Identifiers alone grant no access.

Version 4 adds [an index](src/schema.rs) for project boards filtered by status and paged by ticket ID. [Version 5](src/migrations/v0005.rs) installs [`pg_trgm` and a GIN index](../../docs/database.md#extensions-and-operator-classes) for case-insensitive title searches. The pinned PostgreSQL image supplies the extension. This disposable database owns it exclusively.

Run `cargo run --locked --offline -p pack-dispatch -- --migration-sql 5 --down` to see why the index must be removed first. The [authoring guide](../../docs/database.md#authoring-a-migration) shows how to draft a nullable ticket column and register it in [the manifest](src/migrations.rs).

The sandbox adds a second index that depends on `pg_trgm` and checks that a failed reversal preserves both indexes and version 5. After removing that dependency it uses [`--revert-to 3`](../../docs/database.md#reverting-migrations) to remove both migrations and `--migrate` to restore them. The legacy ticket keeps its UUID and activity. Versions 1 through 3 have no reverse steps.

The administrative `--schema-snapshot` command prints [versioned table metadata](../../docs/database.md#inspecting-a-live-schema). The showcase compares both a fresh install and an upgrade with the reviewed [schema snapshot](schema.jsonl). The [`--schema-check` command](../../docs/database.md#checking-for-schema-drift) reports an unexpected search index even when the recorded version is correct.

The [structure export](../../docs/database.md#restoring-a-postgresql-structure) restores version 3 in an empty cluster with the `dispatch_app` role. The example checks that projects, tickets and activity are empty, upgrades to version 5 and creates a project as `dispatch_app`.

## Limit request time

The service defaults to a five-second cap per socket operation. Start the compiled
service with `--request-timeout-ms 3000` to also limit each request to three
seconds of elapsed time. The upgrade exercise in `scripts/showcase dispatch`
uses that flag. The ordinary tour uses the default.

The [request budget](../../crates/http_server/README.md#optional-request-deadline)
includes idle time and resets after a response flush. Expiry closes that
connection and the listener continues. It cannot preempt a synchronous handler
or cancel a database write. After a missing or partial response, read the ticket
and its history before deciding whether to retry.

## Try an edit conflict

The console starts with three tickets. An exclamation mark indicates high priority.

```text
Project 1    3 tickets
OPEN     1
    #3   v1   Publish observing schedule
DOING    1
  ! #1   v2   Calibrate "North" & check Ada's $1 sensor
DONE     1
    #2   v3   Repair dome shutter
```

Enter these commands in order.

```text
board doing high
board doing high -- north
board focus
workload
move 1 2 done
move 1 2 done
history 1
event 1 1
board
new Fieldwork
add high Replace the rain gauge
inbox high
inbox focus -- rain gauge
board
use 1
quit
```

The first move takes ticket 1 from version 2 to version 3. The repeated edit returns HTTP 409. History shows exactly three events. The new project has its own board. Use `projects` to list projects and `help` for all commands.

Before quitting, try `show 1`. Copy the UUID it prints and run `show UUID` with that value. Both commands read the same ticket. Switch to the other project and repeat the UUID lookup to see HTTP 404.

## Trace a read

`projects focus` calls `GET /projects?tickets=focus` and returns each project with a focus ticket once. Use `projects any` or `projects none` to check for tickets. `projects ever_done` follows tickets to their activity records, so a reopened ticket still counts. These [association filters](../../docs/database.md#association-filters) page by project ID even if one project has more matches than a full page. The console follows every page.

Use `GET /projects/preview` for up to two focus ticket IDs per project, in ascending ID order. For example, if project 1 returns `[3, 8]`, request `/projects/preview?project=1&after_ticket=8` for its next two. Other projects keep their first two tickets. An empty list keeps the project visible. The [joined query](../../docs/database.md#paging-children-per-parent) applies the focus rule before the limit. Pass `after` separately to advance past a project ID.

Type `workload` to see every project's focus count and first matching ticket in board order. `GET /projects/workload` runs one [grouped left join](../../docs/database.md#grouping-joined-rows) per page. The focus rule lives in `ON` so even projects with no matching tickets appear with `focus_count` zero and `first_ticket_id` null. The console follows the project ID cursor automatically.

`board doing high` sends `GET /projects/1/tickets?status=doing&priority=high`. The router validates the filters. The [store](src/store.rs) constructs a typed SELECT, applies a required project scope with `HasMany`, and orders by ticket ID. Each page binds its own filters and exclusive cursor.

`board focus` requests `GET /projects/1/tickets?view=focus`. The [shared rule](../../docs/database.md#grouped-filters) includes high-priority tickets and tickets in progress, then excludes completed work. Each board keeps its own project scope around the entire rule. `inbox focus` uses the same rule across projects. Combine it with other filters, for example `board focus normal` shows normal-priority work in progress.

Append `-- TEXT` to either command to search titles. For instance, `board doing high -- north` finds the seeded “North” ticket with `GET /projects/1/tickets?status=doing&priority=high&q=north`. A [typed substring filter](../../docs/database.md#text-search) ignores case and treats percent signs and underscores literally. The query parameter `q` accepts 1–128 printable ASCII bytes after URL decoding and rejects all-space values. Encode a literal percent sign as `%25` in a URL.

`inbox high` calls `GET /tickets?priority=high`. The [inbox query](src/store.rs) follows `Ticket::owner()?` with an [inner join](../../docs/database.md#association-joins). Each ticket has one required project, so a page of up to ten pairs keeps the ticket cursor and ordering. Each JSON item contains a `ticket` and a `project` read in the same PostgreSQL snapshot. This single-user inbox spans all projects.

Use `event 1 1` to see the first recorded status of ticket 1 alongside its current state and project. The [store](src/store.rs) follows [two inner joins](../../docs/database.md#joining-multiple-associations) from activity to ticket to project. The historical event stays the same when the ticket changes. The project and ticket describe their state at the time of the read. A missing version or a project mismatch returns 404.

`history 1` reads ticket and project IDs alongside activity in a single [projected left join](../../docs/database.md#selecting-joined-fields). The ticket must belong to the requested project or the server returns 404. The cursor filters events in `ON`, so a ticket with no later events returns an empty page. Each event's ticket ID is checked before the server returns it.

History and the framed export carry the same JSON. Each new event includes a [UTC timestamp](../../docs/database.md#utc-timestamps). Legacy events have `"occurred_at": null`. Use the version as the cursor because multiple events can share an instant.

```json
{"ticket_id":1,"version":2,"status":"doing","occurred_at":"2024-02-29T23:59:59.123456Z"}
```

## Trace the write

1. [client.py](client.py) sends a form body such as `version=2&status=done`. [main.rs](src/main.rs) feeds incoming chunks to [pack_http](../../crates/http) and hands one request at a time to the router.
2. [input.rs](src/input.rs) accepts only the two writable fields. It rejects duplicate keys, invalid escapes, invalid IDs and unknown states. The `cast!` expression uses the model field validators and builds a typed changeset or a list of field errors.
3. [store.rs](src/store.rs) uses the [project and ticket key](../../docs/database.md#named-and-composite-keys) `Ticket::on_board()?.update((project, id))?` with `guard` for the previous status and `expect_version` for the ticket’s [declared counter](../../docs/database.md#declaring-a-lock-version). [`update_checked`](../../docs/database.md#checked-writes) keeps the board and ticket IDs together when distinguishing a conflict (409) from a missing ticket (404). The SQL update matches the project, ticket, current version and permitted transition together. Only `open → doing → done → open` is allowed.
4. The [named transaction plan](../../docs/database.md#named-transaction-steps) passes the validated result of `move_ticket` or `create_ticket` to `append_activity`. This step uses `Ticket::activities()?.insert_with_key(ticket, &identity, ticket.version)?`. The `Activity::identity()?` declaration supplies the ticket and version columns for the insert and checks both values on the returned row. A failed operation rolls back. An uncertain commit returns a storage error. Read the current state before deciding whether to retry.
5. [output.rs](src/output.rs) serializes printable ASCII fields as JSON. The export route wraps each event in a [pack_frame](../../crates/frame) message. The console independently decodes its four-byte big-endian length and prints the history.

## Move a ticket with JSON

Run `scripts/showcase dispatch` to try this edit on the disposable board. The
tour sends a string version first and checks for a 400 field error. The same
revision then succeeds with a numeric version. The tour checks the resulting
ticket and its PostgreSQL activity history.

```python
# In the isolated client, starting with ticket 1 in progress at version 2
from client import request
ticket = request("/projects/1/tickets/1/move", {"version": 2, "status": "done"}, as_json=True)
assert ticket["version"] == 3
```

Only the move route accepts JSON. The first byte after JSON whitespace selects
the decoder. A leading `{` selects an object with no fallback to form decoding.
The request view does not expose Content-Type. The existing 1024-byte body cap
applies before validation. Supply exactly one positive integral `version` in the
signed 64-bit range and one `status` string (`open`, `doing` or `done`).
The typed JSON decoder preserves integral values without floating-point rounding.
Both encodings use the same transition rules, stale-version check and transaction.

## HTTP contract

The table uses `P` and `T` for positive decimal project and ticket IDs. POST bodies use form encoding with literal field names or, for moves, a JSON object. Duplicate and unknown fields are rejected. GET routes support HEAD. List routes return at most ten records ordered by ID or history version. Pass `?after=10` to resume strictly after that value.

| Method and target | Inputs | Successful result |
| --- | --- | --- |
| POST /projects | `name` up to 64 bytes | 201 with project |
| GET /projects | Optional `after` and `tickets` (`any`, `none`, `focus`, `ever_done`) | Project list |
| GET /projects/preview | Optional `after`, optional pair `project` and `after_ticket` | Project IDs with up to two `focus_ticket_ids` each |
| GET /projects/workload | Optional `after` | Project IDs and names with focus counts and first matching ticket IDs |
| POST /projects/P/tickets | `title` up to 128 bytes, `priority` high or normal | 201 with open ticket at version 1 |
| GET /projects/P/tickets | Optional `view=focus`, `after`, `status`, `priority` and `q` | Project ticket list |
| GET /tickets | Same filters | Cross-project inbox |
| GET /projects/P/tickets/T | None | One ticket |
| GET /projects/P/tickets/by-uuid/UUID | None | One ticket in this project, 400 for a malformed UUID, 404 for an unknown or out-of-project ticket |
| POST /projects/P/tickets/T/move | `version` and `status` as form fields or JSON | Updated ticket |
| GET /projects/P/tickets/T/events/V | Positive version V | Historical event, current ticket and project |
| GET /projects/P/tickets/T/history | Optional cursor | Activity list |
| GET /projects/P/tickets/T/export | Optional cursor | Same events as framed JSON |

Malformed input returns 400. Missing records or mismatched projects return 404. Duplicate names, stale revisions and illegal transitions return 409. The named unique constraint on the project insert maps a duplicate to `{"errors":[{"field":"name","code":"taken"}]}`. Storage errors return a generic 500. The sequential server allows 16 requests per connection, 8192 head bytes and 1024 body bytes. It has no authentication, TLS or production access controls.

## Read request logs

Run `scripts/showcase dispatch` to print a real failed edit from the tour.
The service uses [pack_log](../../crates/log) to write JSON lines to stderr.
Filter by `request_id` to join the transaction, application decision and
HTTP response. A failed history append looks like this (timings vary).

```json
{"time_us":812,"level":"ERROR","component":"postgres","message":"transaction","request_id":17,"outcome":"rolled_back","step":"append_activity","duration_us":300}
{"time_us":812,"level":"ERROR","component":"dispatch","message":"move_ticket","request_id":17,"accepted":false}
{"time_us":812,"level":"ERROR","component":"http","message":"response","request_id":17,"method":"POST","route":"/projects/:project/tickets/:ticket/move","status":500,"duration_us":312}
```

Ticket creates and moves report the typed transaction plan result after
the driver returns. The database duration covers the entire plan. A commit
error does not establish rollback. Other requests emit just the HTTP event.
All three timestamps use the response decision time in microseconds since
the access logger started. No log write holds a database transaction open.

IDs count from 1 across connections and restart with the process. The monotonic HTTP
duration covers parsing from the first input chunk through response selection.
It excludes idle time before that chunk and socket output. The status records
the application decision even if delivery later fails. The same route reports
200 on success and 500 on storage failure. The tour verifies rollback separately.

Only fixed labels and numbers are emitted. Unknown method tokens become `other`.
An observed parser rejection uses `unknown` and `unparsed`. Idle disconnects
produce no record. The caller owns the sink and log failures are best effort.
No request ID header or general middleware is required.

## Break the second write

The [guided tour](acceptance.py) and [test harness](../../scripts/dispatch) check two projects and fifteen tickets. The harness removes the application's permission to append history. A valid move now fails on its second statement. A fresh read must show the ticket and its history at version 3. The harness restores the permission, reopens the ticket and independently checks the focus selection and all 22 activity rows with SQL. Finally it stops PostgreSQL and checks the HTTP error.

Run `cargo test --offline -p pack-dispatch` for fast local checks. The [application tests](src/tests.rs) use [pack_check](../../crates/check) and [pack_iotest](../../crates/iotest) to recover 128 seeded histories across interruptions and short reads. Those two packages are test dependencies. The [manifest](Cargo.toml) shows the packages needed by the running service. Projects, tickets, rules, SQL, and the client all live in this example.
