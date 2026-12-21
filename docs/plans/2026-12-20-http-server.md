# Small HTTP server library

Status: First dispatcher slice complete. Later serving and app checkpoints extend it.

## Scope and ownership

`pack_http` owns native request grammar, bounded framing and response encoding.
`pack_http_server` supplies handlers, routing and middleware above that wire layer.
Notes delegates only its GET/HEAD read-by-ID path; POST, SQL, migrations and its
sequential connection loop retain their existing behavior. No framework dependency
or parser grammar expansion is required.

## Prioritized catalog

Design references are official [Go net/http](https://pkg.go.dev/net/http),
[Go routing](https://go.dev/blog/routing-enhancements),
[Express middleware](https://expressjs.com/en/guide/using-middleware/) and
[Express routing](https://expressjs.com/en/guide/routing.html).
These inform a small library rather than promise framework compatibility.

| Priority | Capability | Existing surface and decision |
| --- | --- | --- |
| P0 | Handler and method/path mux | Replace inline read conditions with borrowed Request, optional owned Response and typed app errors. Registration order decides the first handled route. GET can serve HEAD. |
| P0 | Named parameters | Capture a single nonempty raw segment such as `:id`. Legacy routing retains raw-target behavior; no decoding, regex, catchall or redirect. |
| P0 | Ordered middleware | Explicit wrappers enter outside-in and exit inside-out. Short circuit, decline and typed errors have deterministic behavior. |
| P0 | Responses and errors | Preserve full HEAD representation until encoding omits body bytes. The caller owns fallback and error policy. |
| P0 | Tests and recorder | Synthetic state records ordering, short circuit, fallthrough and errors. Notes acceptance checks GET/HEAD, POST, missing IDs and valid pipelines. |
| P1 | Listen and lifecycle | Reusable bounded sequential loopback serving, explicit limits and cooperative shutdown; see the serving plan. |
| P1 | Mounting | Defer subrouters until prefix removal and parameter scope are specified. |
| P1 | Request/response conveniences | Add small raw query/body views and typed response helpers without changing accepted syntax. |
| P2 | Error policy | Explicit typed recovery, no implicit retries or exposed database details. |
| P2 | Production transport | Defer concurrency, TLS, deployment, backpressure and operational observability. |
| P2 | Streaming/upgrades | Defer chunking, SSE, WebSockets and HTTP/2 to separate framing designs. |
| P2 | Broad ergonomics | Defer cookies, forms, JSON parsing, static files and broad Express/Go parity. |

## Reviewed acceptance

- Empty/extra path segments and malformed IDs must reach the existing 404 fallback.
- A declined route falls through; an error stops composition without calling next again.
- GET/HEAD must retain representation length and valid pipelined response boundaries.
- Middleware and route matching need recorder tests, not just successful requests.
- Cargo compatibility success does not establish native cross-crate compatibility.
- Registration rejects malformed patterns without panicking.

## Validation and rollback

Run `scripts/check`, `scripts/showcase notes` and the package gate documented by
`scripts/bazel-check`. The companion test target is
`//crates/http_server:http_server_test`. Native showcase tests use synthetic notes
and disposable PostgreSQL; they check independent SQL state and offline error responses.
The dispatcher example can also be run with
`cargo run --locked -p pack_http_server --example server_dispatch`.

Recorder tests, actual Notes GET/HEAD/POST acceptance and native composition passed.
The full integrated package gate subsequently passed; see the app checkpoint.
Regression tests do not add functional proofs for routing or middleware. Existing
parser proofs remain separate. Rolling back this library change does not alter
stored data or schema. Production transport and protocol expansion remain deferred.
