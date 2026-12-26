# Notes over HTTP and PostgreSQL

Run `scripts/showcase notes` from the repository root with the [showcase prerequisites](../../README.md#see-it-work). It builds the Rattle server, starts a disposable PostgreSQL 16 cluster, applies the versioned migrations, runs a real TCP client and tears everything down. No host database or published ports are involved. For PostgreSQL 17, run `PACK_POSTGRES_VERSION=17 scripts/showcase notes`.

```text
POST /notes       201 Created, assigned id 1
GET  /notes/1     200 OK, stored text matched exactly
GET  /notes/999   404 Not Found on the same connection
HTTP note service passed loopback acceptance checks.
PostgreSQL independently confirmed both records.
A typed read saw its own write. A second session saw no uncommitted data. Rollback and CHECK rejection confirmed.
Unavailable database returned a framed 500 response.
```

## Inspect the schema

Run `cargo run --locked --offline -p pack-notes -- --migration-sql 5` to see the index SQL without a database. Add `--down` to inspect its reverse. Follow the [authoring guide](../../docs/database.md#authoring-a-migration) to generate a new version and add it to the [registry](src/migrations.rs).

The [compiled Notes command](src/schema.rs) calls `db.migration_status` for `--migration-status` and `db.migrate` for `--migrate`. Use `--migrate-to VERSION` for an inclusive forward target. For a [scheduled batch](../../docs/database.md#scheduling-migration-batches), `--migrate --from 2 --step 1` installs only version 3 and refuses a stale start. Run `--check-migrations` before serving. Exit 4 means versions are still pending.

The showcase checks the first four [typed schema changes](../../docs/database.md#typed-schema-changes) against the original SQL files.

1. [Create notes and the service role](src/migrations/001_notes.sql). The upgrade test inserts two notes here.
2. [Add a creation timestamp](src/migrations/002_created_at.sql). Older notes get the time of the upgrade.
3. [Create revision history](src/migrations/003_revisions.sql) and backfill the first revision for each existing note.
4. [Assign a unique UUID](src/migrations/004_public_id.sql) to each note. The test checks that both [UUIDs](../../docs/database.md#uuid-keys-and-relationships) survive a repeat install.
5. Add [a version-first index](src/migrations/v0005.rs) on revisions. The sandbox uses [`--revert-to 4`](../../docs/database.md#reverting-migrations) to remove only this index, then `--migrate` to reinstall it. Versions 1 through 4 have no reverse steps.

On a separate fresh cluster the showcase runs status, applies the full manifest, verifies a repeat is a no-op and starts the restricted HTTP service.

The administrative `--schema-snapshot` command prints [versioned table metadata](../../docs/database.md#inspecting-a-live-schema). The showcase compares both a fresh install and an upgrade with the reviewed [schema snapshot](schema.jsonl). The [`--schema-check` command](../../docs/database.md#checking-for-schema-drift) reports a missing revision index even when the recorded version is correct.

The [structure export](../../docs/database.md#restoring-a-postgresql-structure) restores version 4 into an empty cluster. Missing `pack_app` makes the restore roll back. With the role in place, the example checks that notes and revisions are empty, upgrades to version 5 and inserts a note as `pack_app`.

Run `scripts/test-migrations` to exercise the [shared database API](../../docs/database.md#schema-migrations) with a small standalone consumer, including concurrent installers and a failed upgrade. It uses the same Rattle and Docker prerequisites.

The [custom field](../../docs/database.md#custom-fields) `NoteBody` gives notes and revisions one validation rule for external input, stored rows and projections.

The [Note declaration](src/model.rs) defines [named keys](../../docs/database.md#named-and-composite-keys) for the ID and public UUID. Each revision uses the pair of note ID and version. A note contains the ID, body, version, [creation time](../../docs/database.md#utc-timestamps) and public UUID. PostgreSQL supplies the ID, time and UUID. The [field write rules](../../docs/database.md#generated-and-insert-only-fields) mark these values `#[generated]`. The application role cannot assign or change them. The revision's `note_id` is `#[insert_only]`, so a revision cannot move to another note through a typed update.

`GET /notes/2/created-at` projects just that instant. For example, the test fixture returns `2024-02-29T23:59:59.123456Z` even though its database session sees March 1 in Kathmandu. `HEAD` returns the same length with an empty body. Edits leave the value unchanged. A missing note returns 404.

`GET /notes/2/public-id` returns the lowercase UUID. Use it in `GET /notes/by-uuid/UUID` to read the same plain text as `GET /notes/2`. Both routes support `HEAD`. A missing note or malformed UUID returns 404. Edits preserve the UUID.

## Trace a single write

1. [serve](src/main.rs) reads loopback TCP on port 8080. [pack_http](../../crates/http) returns one request and the number of bytes consumed. Remaining bytes may begin the next request.
2. [route](src/main.rs) passes the raw body of `POST /notes` to [NewNote::cast](src/model.rs). Only 1–256 printable ASCII bytes with a non-space character are accepted. Clients cannot supply an ID.
3. [Note::create](src/model.rs) uses `Note::insert()?.set(Note::body()?, &change.0)?` with [pack_db](../../crates/db). PostgreSQL assigns an ID under [the application schema](src/schema.rs). The transaction checks the returned body and builds the first revision with [`Note::revisions()?.insert_with_key(&note, &Revision::identity()?, note.version)?`](../../docs/database.md#writing-through-a-has-many-association). The [named plan](../../docs/database.md#named-transaction-steps) runs `create_note` and `append_revision` on one connection. Both commit together. The response contains the decimal ID.
4. `GET /notes/1` calls `Note::read_body` in a new database session. It [projects](../../docs/database.md#projections-and-aggregates) just the ID and body with `pluck_one`, checks the ID and rejects duplicate matches. The response body is the stored text. `HEAD` returns its length without the body. A missing note returns 404.
5. [The client](../../scripts/test-server.py) checks fragmentation, pipelining, reconnects and invalid requests. [The harness](../../scripts/notes) queries the table independently. A separate [transaction example](../../crates/db/examples/transaction.rs) uses the same schema to demonstrate the typed adapter with two sessions. A synthetic trigger changes an inserted body. Notes rejects the mismatch and the harness confirms that the row rolled back. Finally the harness stops PostgreSQL to test the failure path.

## Edit a note

`PUT /notes/2?version=1` takes a replacement body with the same validation as creation. A matching version advances to 2 and returns `200` with body `2`. Repeating the old version returns `409`. A missing note returns `404`. The [typed update](src/model.rs) starts the plan with `revise_note`. It checks the [declared lock version](../../docs/database.md#declaring-a-lock-version) with `expect_version` and records the new version in the revision key. [`update_checked`](../../docs/database.md#checked-writes) reports `Missing` or `Conflict` so the application can stop the plan before `append_revision`. The harness revokes permission to append a revision and checks the previous body and history survive.

`GET /notes?history=edited` returns the IDs of notes with a recorded revision above version 1. Use `history=any` for notes with any revision, including their initial version, and `history=missing` to find gaps. These [association filters](../../docs/database.md#association-filters) return up to ten IDs in ascending order, one per line, without note bodies. Append `&after=2` to continue after note 2. Repeated or invalid parameters return 400. `HEAD` returns the same content length.

Use `GET /notes?history=recent` for the two latest revision numbers per note. Each line starts with the note ID. A line containing just the ID means this page has no revisions. If the response includes `2 12 11`, request `/notes?history=recent&note=2&before=11` to get versions 10 and 9 for note 2. The other notes still show their newest versions. Use `after` to move past a note ID. One [joined query](../../docs/database.md#paging-children-per-parent) reads up to ten notes without fetching bodies.

Use `GET /notes?history=summary` to audit revision history without fetching any bodies. Each line gives the note ID, revision count and latest version. For example, `2 12 12` means note 2 has twelve recorded revisions and its latest is version 12. A note without revisions has a zero count and a dash for the version. The [grouped left join](../../docs/database.md#grouping-joined-rows) counts every revision before limiting the page to ten notes. Continue with `&after=2` for IDs above 2.

Compare any two versions with `GET /notes/2/compare?from=1&to=12`. The [query](src/model.rs) joins the same [association twice](../../docs/database.md#joining-multiple-associations), once per version. Both revisions come from one snapshot even if the first is outside the latest ten entries.

The response has two lines in request order. Each line contains the requested version, one space and the saved body. A missing revision produces just its version and a newline. A missing note returns 404. Both version parameters are required and must be positive decimal IDs. Unknown or repeated parameters return 400.

`GET /notes/2/revisions` uses a [left join](../../docs/database.md#association-joins) on `Note::revisions()` to return the latest ten entries, newest first. The [field selection](../../docs/database.md#selecting-joined-fields) reads only the ID from the current note, plus each revision's version, body and relationship key. A missing note returns `404`. An existing note without revisions returns `200` with an empty body. Each line is a decimal version, one space, the original body and a newline. Read the first version before editing. `HEAD` returns the same content length.

## What crosses the wire?

The first request contains a quote and a literal `$1`. The client splits the request over four writes. HTTP lines below use CRLF on the wire, with no trailing newline in the body.

```http
POST /notes HTTP/1.1
Host: localhost
Content-Length: 14

Ada's note; $1
```

The application sends `INSERT INTO "public"."notes" ("body") VALUES ($1) RETURNING "id", "body", "version", "created_at", "public_id"` as the statement. The 14 body bytes travel in a separate Bind field. The client checks the following responses on that same connection.

| Request | Status | Response body |
| --- | --- | --- |
| `POST /notes` | 201 | `1` |
| `HEAD /notes/1` | 200 | Empty, with a declared length of 14 |
| `GET /notes/1` | 200 | `Ada's note; $1` |
| `GET /notes/999` | 404 | Empty, then the connection closes |

## Adapt the example

Start with the [application manifest](Cargo.toml). Keep your schema and validation in the application. Replace the note model, migration and routes together. The [data layer guide](../../docs/database.md) explains how to use the shared model API as the application grows.

The example serves one connection at a time, with an 8192-byte head limit, a 256-byte body limit, five-second socket operation timeouts and up to 16 requests per connection. These are application choices. Use only the disposable environment. Trust authentication, plain TCP and the absence of access controls make this unsuitable for real data or public traffic.

GET/HEAD `/notes/:id` now runs through [`pack_http_server`](../../crates/http_server).
The model validates the raw captured ID. Missing, malformed and unmatched reads retain
the existing 404 fallback. POST and the sequential socket loop remain app-owned.

## Local telemetry

Telemetry is available only with PostgreSQL. Combining `--telemetry` with other arguments exits with status 2.

On Linux with a disposable migrated Notes database, run the following from the repository root.

```sh
cargo build --offline -p pack-notes
target/debug/pack-notes --telemetry
```

In another terminal, send a request and inspect the local Prometheus text.

```sh
curl -H 'traceparent: 00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01' \
  --data 'example' http://127.0.0.1:8080/notes
curl http://127.0.0.1:8080/metrics
```

The flag enables the metrics endpoint and structured JSON on stderr. Without the flag the endpoint stays absent. Timings cover routing and application work, excluding parsing, response writes and the scrape itself. A declined dispatcher route has no winner and uses `unmatched`. No query, body or SQL is exported.

Sampled requests produce an HTTP span and child records from up to 32 retained driver events. Each child reports the driver's measured duration. Log time is the request completion time, since the query log has no absolute timestamps. This correlation requires the sequential Notes server. Do not share a query log across concurrent requests. Missing or invalid parents start a sampled trace using Linux entropy. A valid unsampled parent suppresses spans. Entropy or sink failures lose observations and never replay requests. Keep this demo private because callers can influence sampling and read aggregate counts.

Stop the server before running `python3 examples/notes/test-telemetry.py target/debug/pack-notes`. This Linux smoke test starts its own processes and inserts synthetic rows in the disposable database. It requires port 8080 free and uses /dev/full to exercise a failing sink.

## Experimental SQLite runtime mode

PostgreSQL remains the default. On Linux with system SQLite installed:

```
cargo run --offline -p pack-notes --features sqlite -- --sqlite /tmp/fresh-notes.db
```

This explicit opt-in applies/checks SQLite migrations and serves the same routes
on 127.0.0.1:8080. Existing administrative commands remain PostgreSQL commands.
This is Rust compatibility functionality, not a proof-enabled native adapter.
See [the experimental adapter](../../experiments/sqlite/README.md) for tests and
limits; prototype schema identities are not a released compatibility promise.
