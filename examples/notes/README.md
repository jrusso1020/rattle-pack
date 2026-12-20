# Notes over HTTP and PostgreSQL

Run `scripts/showcase notes` from the repository root with the [showcase prerequisites](../../README.md#see-it-work). It builds the Rattle server, starts a disposable PostgreSQL 16 cluster, applies the migration, runs a real TCP client and tears everything down. No host database or published ports are involved.

```text
POST /notes       201 Created, assigned id 1
GET  /notes/1     200 OK, stored text matched exactly
GET  /notes/999   404 Not Found on the same connection
HTTP note service passed loopback acceptance checks.
PostgreSQL independently confirmed both records.
Unavailable database returned a framed 500 response.
```

## Trace a single write

1. [serve](src/main.rs) reads loopback TCP on port 8080. [pack_http](../../crates/http) returns one request and the number of bytes consumed. Remaining bytes may begin the next request.
2. [route](src/main.rs) passes the raw body of `POST /notes` to [Changeset::cast](src/model.rs). Only 1–256 printable ASCII bytes with a non-space character are accepted. Clients cannot supply an ID.
3. [Note::create](src/model.rs) passes fixed SQL and a separate value to [pack_repo](../../crates/repo). PostgreSQL assigns an ID under [the application schema](migrations/001_notes.sql). The application validates the returned row and responds with the decimal ID.
4. `GET /notes/1` calls `Note::find` in a new database session. The response body is the stored text. `HEAD` returns its length without the body. A missing note returns 404.
5. [The client](../../scripts/test-server.py) checks fragmentation, pipelining, reconnects and invalid requests. [The harness](../../scripts/notes) queries the table independently, then stops PostgreSQL to test the failure path.

## Adapt the example

Start with [two dependencies](Cargo.toml). Keep your schema and validation in the application. Replace the note model, migration and routes together. The [data layer plan](../../docs/database.md) explains when a shared modeling API would help.

The example serves one connection at a time, with an 8192-byte head limit, a 256-byte body limit, five-second socket operation timeouts and up to 16 requests per connection. These are application choices. Use only the disposable environment. Trust authentication, plain TCP and the absence of access controls make this unsuitable for real data or public traffic.
