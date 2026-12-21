# Notes over HTTP and PostgreSQL

Run `scripts/showcase notes` from the repository root with the [showcase prerequisites](../../README.md#see-it-work). It builds the Rattle server, starts a disposable PostgreSQL 16 cluster, applies the versioned migrations, runs a real TCP client and tears everything down. No host database or published ports are involved.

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

The [compiled Notes command](src/schema.rs) calls `db.migration_status` for `--migration-status` and `db.migrate` for `--migrate`. Use `--migrate-to VERSION` for an inclusive forward target. The showcase stops at version 1, writes two notes and checks both after upgrading to version 2. The [third migration](src/migrations/003_revisions.sql) then backfills a first revision for each existing note. On a separate fresh cluster it runs status, applies the full manifest, verifies a repeat is a no-op and starts the restricted HTTP service. All three versions use [typed schema changes](../../docs/database.md#typed-schema-changes). The showcase compares the recorded SQL with the original files. The [first version](src/migrations/001_notes.sql) creates the table and role. The [second](src/migrations/002_created_at.sql) adds a timestamp. Older rows get the time of the upgrade.

Run `scripts/test-migrations` to exercise the [shared database API](../../docs/database.md#schema-migrations) with a small standalone consumer, including concurrent installers and a failed upgrade. It uses the same Rattle and Docker prerequisites.

The [Note declaration](src/model.rs) generates its typed ID filter and row decoder. It reads the ID, body and version and leaves the timestamp to PostgreSQL. See [typed models](../../docs/database.md#typed-models).

## Trace a single write

1. [serve](src/main.rs) reads loopback TCP on port 8080. [pack_http](../../crates/http) returns one request and the number of bytes consumed. Remaining bytes may begin the next request.
2. [route](src/main.rs) passes the raw body of `POST /notes` to [NewNote::cast](src/model.rs). Only 1–256 printable ASCII bytes with a non-space character are accepted. Clients cannot supply an ID.
3. [Note::create](src/model.rs) uses `Note::insert()?.set(Note::body()?, &change.0)?` with [pack_db](../../crates/db). PostgreSQL assigns an ID under [the application schema](src/schema.rs). The transaction checks the returned body and builds the first revision with [`Note::revisions()?.insert(&note)?`](../../docs/database.md#writing-through-a-has-many-association). The [named plan](../../docs/database.md#named-transaction-steps) runs `create_note` and `append_revision` on one connection. Both commit together. The response contains the decimal ID.
4. `GET /notes/1` calls `Note::read_body` in a new database session. It [projects](../../docs/database.md#projections-and-aggregates) just the ID and body with `pluck_one`, checks the ID and rejects duplicate matches. The response body is the stored text. `HEAD` returns its length without the body. A missing note returns 404.
5. [The client](../../scripts/test-server.py) checks fragmentation, pipelining, reconnects and invalid requests. [The harness](../../scripts/notes) queries the table independently. A separate [transaction example](../../crates/db/examples/transaction.rs) uses the same schema to demonstrate the typed adapter with two sessions. A synthetic trigger changes an inserted body. Notes rejects the mismatch and the harness confirms that the row rolled back. Finally the harness stops PostgreSQL to test the failure path.

## Edit a note

`PUT /notes/2?version=1` takes a replacement body with the same validation as creation. A matching version advances to 2 and returns `200` with body `2`. Repeating the old version returns `409`. A missing note returns `404`. The [typed update](src/model.rs) uses the same plan with `revise_note` as the first step. A missing or stale note stops the plan before `append_revision`. The harness revokes permission to append a revision and checks the previous body and history survive.

`GET /notes/2/revisions` uses a [left join](../../docs/database.md#association-joins) on `Note::revisions()` to return the latest ten entries, newest first. A missing note returns `404`. An existing note without revisions returns `200` with an empty body. Each line is a decimal version, one space, the original body and a newline. Read the first version before editing. `HEAD` returns the same content length.

## What crosses the wire?

The first request contains a quote and a literal `$1`. The client splits the request over four writes. HTTP lines below use CRLF on the wire, with no trailing newline in the body.

```http
POST /notes HTTP/1.1
Host: localhost
Content-Length: 14

Ada's note; $1
```

The application sends `INSERT INTO "public"."notes" ("body") VALUES ($1) RETURNING "id", "body", "version"` as the statement. The 14 body bytes travel in a separate Bind field. The client checks the following responses on that same connection.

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
