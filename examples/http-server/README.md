# Native small-app quickstart

This complete [main.rs](src/main.rs) registers GET `/health`, GET `/hello/:name`,
POST `/echo`, a controlled application-error example and POST `/stop`. It uses
`Dispatcher::http`, function middleware and explicit typed recovery. A second route
group under `/api/v1` mounts health at its root, a named greeting, echo and raw query
views with group-only middleware. Flat routes remain available. GET `/private` demonstrates a synthetic authorization check and fixed-origin CORS.
It reuses existing JSON/logging libraries, opens no database connection and adds
no framework or external listener.

## Fresh native consumer

Use an existing Linux x86-64/AVX2 environment with the repository-pinned Bazel 9.3.1,
GCC and Rattle 3237c1496 toolchain described in [verification](../../docs/verification.md).
For the prebuilt route, the pinned compiler and recorded standard-library checks must
already be installed in the upstream `rattle/build` folder. The following commands
create a new consumer, separate from this workspace, using the public library targets:

```sh
PACK=/absolute/path/to/rattle-pack
RATTLE=/absolute/path/to/upstream/rattle
mkdir -p hello/src
cp "$PACK/examples/http-server/src/main.rs" hello/src/main.rs
cp "$PACK/examples/http-server/consumer.MODULE.bazel" hello/MODULE.bazel
cp "$PACK/examples/http-server/consumer.BUILD.bazel" hello/BUILD.bazel
cd hello
bazel build --jobs=1 --override_module=rattle="$RATTLE" --override_module=rattle_pack="$PACK" --define checked=take //:quickstart
python3 "$PACK/scripts/test-http-quickstart.py" bazel-bin/quickstart --mounted
bazel run --jobs=1 --override_module=rattle="$RATTLE" --override_module=rattle_pack="$PACK" --define checked=take //:quickstart -- 8080
```

`checked=take` uses the documented recorded standard-library evidence. The quickstart
adds no functional contracts or security guarantee. It installs no tooling. With a
source-built toolchain, follow its verification instructions instead of the prebuilt flag.

In another terminal in that same local environment:

```sh
curl --include http://127.0.0.1:8080/health
curl --include 'http://127.0.0.1:8080/hello/Ada?view=short'
curl --include --head http://127.0.0.1:8080/hello/Ada
curl --include -X POST http://127.0.0.1:8080/health
curl --include -X POST http://127.0.0.1:8080/stop
```

Health returns JSON `{"ok":true}`. The greeting is UTF-8 text. Unknown paths return
404; POST `/health` returns 405 with `Allow: GET, HEAD`. HEAD retains the declared
representation length without body bytes. POST `/stop` finishes its response, closes
the connection and releases the owned listener. Omitting the port selects a disposable
OS-assigned port, printed as `Ready 127.0.0.1:<port>`.

## Register routes and wrappers

The source uses ordinary functions with the `HandlerFn` signature. Add another
`routes.route(b"GET", b"/path/:id", HandlerFn(handler))` before serving. `param_text`
views named raw segments as UTF-8. Query bytes do not participate in HTTP-aware route
matching; percent escapes remain literal (`%41da` is not decoded to `Ada`). The sample
caps greeting names at 32 bytes. Routes otherwise run in registration order; explicit
HEAD registrations take priority over GET fallback in HTTP-aware mode.

`Chain::new(MiddlewareFn(audit), routes)` enters middleware, calls next, then exits.
`Recover::new(chain, recover)` maps typed errors from both middleware and routes into
an explicit response. GET `/error` demonstrates a bounded 500 and keeps the server
running. None still falls through to 404. Panics and transport errors are not recovered.
The final console counts make entry/exit and error handling observable without logging
request data. JSON responses label caller-provided representation bytes; this example's
health document is a fixed literal. Use an application JSON encoder for dynamic JSON.

## Mount a scoped group

Build a child `Dispatcher::http()` with `/` and `/hello/:name` routes, then wrap it:

```rust
let group = Mount::new(b"/api/v1", Chain::new(MiddlewareFn(group_audit), api)).unwrap();
let routes = Fallback::new(group, routes);
```

The complete source includes the imports and callbacks. `/api/v1` and `/api/v1/`
select the child root. `/api/v10` does not select the group, and child trailing slashes
remain significant. Captures and query bytes stay raw; a mounted handler sees a relative
target. Prefixes are literal, with no inherited parent parameters. Group middleware
runs on all selected prefixes, including child 404/405, but not on flat-only requests.
Fallback tries flat routes only on None: a group's response or typed error is final,
and method sets are not combined across groups. See the crate guide for full rules.

Try `curl --include http://127.0.0.1:8080/api/v1/hello/Ada` or the existing automated
consumer harness. Its `--mounted` flow adds six integration requests before the
unchanged twelve-request flat pipeline. Final counters verify 18 outer entries/exits and five group entries/exits;
only the flat stop route shuts down the process.

## Limits and verification

The example uses `ServerLimits::default`: 8192-byte request heads, 256-byte request
and response bodies, 16 requests per connection, 16 accepted connections, five-second
per-operation I/O timeouts and ten-millisecond accept polling. Body limits apply before
handler execution. HEAD representations must fit the response cap. Shutdown is shared,
one-way and cooperative; an arbitrary handler cannot be forcibly cancelled. The app now selects a two-second elapsed request deadline. An optional two-worker
mode is described below. There is no TLS or production deployment claim.

From the Pack workspace, the Rust equivalent is:

```sh
cargo build --locked --offline -p pack-http-quickstart
python3 scripts/test-http-quickstart.py target/debug/pack-http-quickstart
```

With the existing pinned native compiler and Docker setup (including a suitable
`DOCKER_CONTEXT` and mounted `RATTLE_TMP` when required):

```sh
RATTLE_TOOLS=/path/to/rattle-x86_64-linux scripts/http-serving quickstart
```

That command builds with native `rattle-run --proved`, runs the same synthetic socket
harness inside a disposable network-none container, and publishes no host ports.
`scripts/check` tests the Rust flow; `scripts/bazel-check` names the wire and companion
test targets, builds this example, and repeats the flow as a fresh native consumer.
The focused mounted flow runs in that fresh consumer; exhaustive prefix and ordering
rules stay in companion unit tests.
See the [milestone plan/evidence](../../docs/plans/2026-12-20-http-app.md).

## Header policy example

`header_policy` accepts exactly one `Authorization: Bearer synthetic-demo` for
`/private`. A missing or duplicate value returns 401 with a Bearer challenge.
It accepts one Origin equal to `https://client.example`; other or repeated origins
return 403. OPTIONS `/private` accepts that origin, GET and an optional single
Authorization requested field. Successful CORS responses use a fixed allowlisted
origin, `Vary` for Origin and preflight inputs, and no credential grant. Responses passing the Origin policy use
`Cache-Control: no-store` on `/private`. No header values enter console logs.
Change these deliberately for an application; this synthetic token is not real auth.

The normal automated harness now starts a separate process for policy acceptance,
including duplicate fields, denied origins and preflights. The same checks run for
the pinned native executable and fresh consumer. `Request.header_values` uses the
parser's retained validated fields. `Response.append_header` rejects invalid bytes,
reserved fields and over-budget fields before serialization.

## Query and typed JSON

GET `/search?q=one+two&q=%E2%98%83&q=%2526` returns text `one two|☃|%26`.
Missing equals and empty values remain distinct. Invalid UTF-8 returns 400; raw query,
field count and decoded byte caps are 128, 8 and 96. No query data enters logs.
POST `/count` requires Content-Type application/json (optional UTF-8 charset), a body
at most 128 bytes, and exactly one integer `count` from 1 through 100. For example,
`{"count":3}` returns that JSON. Missing/unsupported media is 415, malformed JSON 400,
invalid shape/type/range or duplicate members 422, and oversized input 413.
The underlying socket body cap remains 256 bytes. Compressed input is rejected.

The example uses pack_db's existing Jsonb parser and EmbedValue validation, following
Dispatch's narrow scalar-schema duplicate policy. It adds no JSON parser and opens
no database. Include the public pack_db target in native consumers; the supplied
consumer BUILD and Cargo manifests already do. Byte/depth/numeric limits of that
existing parser remain applicable. The normal harness exercises both invalid input
and a successful typed request through actual sockets.

## Complete bounded service and correlation

The guide source now combines routing/mounts, function middleware, explicit recovery,
request/response fields, raw and decoded queries, typed JSON and a two-second elapsed
request budget. The default CLI remains sequential; `bazel-bin/quickstart concurrent` (or
`cargo run -p pack-http-quickstart -- concurrent`) selects two owned worker contexts
on a disposable loopback port. The Rust/native consumer files use the same source.
All existing limits remain explicit: 8192-byte heads, 256-byte wire bodies/responses,
16 requests per connection, 16 globally accepted connections, five-second per-operation
I/O timeouts and ten-millisecond admission polling. JSON and query caps are narrower.
Idle concurrent clients expire without stopping unrelated clients. The sequential
adapter keeps its existing fail-fast transport policy.

Each outer dispatch gets a server-generated process-local numeric ID, exposed as
`X-Request-Id` and in a structured pack_log record. Caller-provided IDs are ignored.
Recovered errors and final 404s retain correlation. Records contain only the ID,
elapsed process time, a static message and a failure flag; headers, targets, params,
query/body bytes and raw errors are omitted. These are local correlation IDs, not a
distributed trace or an authentication credential.

The caller owns one shared 8192-byte log buffer and serializes whole records under
its mutex. When full, it counts dropped records and keeps serving; it never retries
business operations. Records and `Logs dropped=N` are printed only after drain.
This intentionally bounded demonstration does not promise durable or live logging.
Worker contexts are separately mutable; ID/log state is explicitly shared by Arc.
Cooperative handlers/destructors must finish themselves. Synchronous side effects
cannot be cancelled or rolled back by a deadline.

The normal harness verifies the complete API in concurrent mode, header/log ID
correlation, a real two-second idle deadline with continued service, and all 256
bounded dispatches while the log buffer fills and counts losses. It retains prior
routing, mounted, auth/CORS and typed-input acceptance.

### Evidence boundary

The HTTP/server-only concurrent API and its independent native consumer passed
proof-enabled builds and runtime drain acceptance. The complete JSON consumer's
proof-enabled build is locally blocked by the unchanged model test theorem exceeding
this cloud machine's 16 GiB cap, including a one-thread scheduling retry. Complete-app
native builds and sockets are therefore checked explicitly unproved and do not add
proof evidence. The repository's normal native BUILD targets and hosted gates remain
proof-enabled and must pass before merge. No DB source or CI check was weakened.
TLS, arbitrary streaming, HTTP/2 and broad Express compatibility remain deferred.
