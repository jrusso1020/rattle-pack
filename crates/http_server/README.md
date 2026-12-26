# pack_http_server

Small HTTP/1.1 app primitives over `pack_http`: handlers, named routes, explicit
middleware, typed response helpers and bounded sequential or owned-worker loopback serving.
The parser and wire encoding stay in `pack_http`. There are no framework dependencies.

Start with the [native quickstart](../../examples/http-server/README.md) and its
[complete source](../../examples/http-server/src/main.rs). It registers health and
parameterized routes, function middleware, typed recovery and cooperative stop. The
guide builds a fresh native consumer and tests the actual executable over loopback.

## Routes and handlers

`Handler<C, E>` borrows `Request`, raw `&[Param]` and mutable app context.
`HandlerFn(function)` adapts ordinary functions. `Ok(Some(response))` handles,
`Ok(None)` declines, and `Err(error)` stops. No handler is automatically retried.

Use `Dispatcher::http()` for app routing, then
`routes.route(b"GET", b"/hello/:name", HandlerFn(hello))`.
Patterns are full paths with literal or `:name` segments; named captures are one
nonempty raw segment. Registration returns false for malformed patterns/methods.
Duplicate routes are allowed for explicit fallthrough. Route order is registration
order, with these HTTP-aware rules:

- Ignore the raw query suffix for path matching; do not decode or normalize bytes.
- GET includes HEAD when no explicit HEAD path is registered. An explicit HEAD path
  takes priority regardless of registration order; if it declines, GET is not retried.
- An unmatched path returns None, which the serving seam renders as empty 404.
- A known path with no matching method returns 405 and deduplicated `Allow` in first
  registration order. GET adds HEAD. A matched method that declines remains a 404.
- Trailing/extra slashes matter. There are no redirects, regexes, catchalls or implicit
  static-over-parameter precedence. Register more specific paths first when needed.

`Dispatcher::new()` preserves the earlier raw-target, insertion-order and decline
behavior, including method mismatch falling through. Notes keeps that legacy profile.
`request_path` / `request_query` are raw slice views; Some(empty) preserves a trailing
question mark. `param_text` and `body_text` validate UTF-8 views only. They do not
percent-decode, parse JSON or normalize repeated query fields.

## Mounted groups

`Mount::new(b"/api/v1", Chain::new(MiddlewareFn(audit), child_routes))` returns
Some for a valid literal prefix. Compose it with flat routes or another group using
`Fallback::new(group, flat_routes)`. No existing Dispatcher API changes.

Prefixes contain nonempty ASCII alphanumeric/underscore/hyphen/dot segments, excluding
`.` and `..`; root `/` is identity. Non-root trailing slashes, params, percent escapes,
query/fragment markers and empty segments are rejected. Matching is raw and case-sensitive
at a segment boundary: `/api/v1` excludes `/api/v10`. Exact mount and mount plus `/`
both become child `/`; other suffix slashes stay significant. Query delimiter/bytes,
method, body, headers and close are preserved. The original caller Request is unchanged.

Mount starts an empty parameter scope. Only child-route captures are passed to leaf
handlers; inherited params and dynamic mount captures are not supported. Middleware
inside Mount sees the relative target and runs for every selected prefix, even a child
decline or 405; outside Mount it sees all original requests. Wrap a leaf for captures.
The owned child Request copies its parser-bounded target/method/body/headers for this additive
API; deeply nested mounts repeat that cost. No original-target field is added.

Fallback calls the next handler only on None, with the original request/params. A
response (including 404/405) or error is final. There is no cross-group Allow union:
first-group method errors take precedence over later matching routes. Group ordering
is explicit; avoid overlapping method sets when a combined method table is intended.
Child HTTP routing keeps its existing HEAD/Allow semantics and response metadata.

## Middleware, errors and responses

`Chain::new(MiddlewareFn(audit), handler)` runs the outer layer first and last.
Middleware receives explicit `next: &dyn Handler<C, E>` and may call it once, return
a response or decline. Arbitrary middleware can call next repeatedly; adapters do not
enforce a once-only call. Use one call for ordinary request flow. Existing `Middleware` implementations and public Chain fields
remain supported. Wrapping a dispatcher supplies no captures yet; wrap an individual
route handler when middleware needs its captures. A dispatcher has one handler type;
HandlerFn supports multiple functions with the same context/error types.

`Recover::new(chain, map_error)` maps typed app/middleware errors into a chosen bounded
response. Placing recovery inside a wrapper does not catch errors emitted outside it.
None remains None. This is not panic catching or I/O recovery. Without an explicit
Recover policy, handler errors propagate and stop the loopback server.

`Response::new(status, bytes)` retains binary encoding. `Response::text(status, str)`
sets text/plain UTF-8. `Response::json(status, bytes)` labels caller-provided JSON;
it neither validates nor serializes JSON. Use constructors: fixed content type/Allow
metadata is private, while status/body access remains available. Native cross-crate
consumers use `into_parts()` to consume a response for a legacy binary adapter; it
discards typed fields, so prefer `encode` when those fields are needed. This is the one
intentional struct-literal source-shape change in this local experimental API.

`Response::encode(close, head_only)` delegates typed fields to `pack_http` and retains
metadata. Keep the full representation for HEAD until encoding omits its bytes.
The legacy wire serializers remain byte-compatible; 405/Allow requires the new typed
fields encoder. `append_header(name, value)` adds bounded validated application fields;
`headers()` views them in append order. Failed appends leave the response unchanged.
The wire encoder revalidates before writing; framing and hop-by-hop fields are reserved.
See the wire crate for the fixed 32-field/4096-byte caps. Response Debug is redacted. Invalid fields return an
explicit error before writing a response; no free-form error message is serialized.

## Serving, limits and shutdown

`serve_connection(&mut io, &handler, &mut context, limits, &shutdown)` works with a
`Read + Write` seam. It handles short/Interrupted transfers, flushes each response,
preserves valid pipelines and reports EOF, request budget, requested close, rejection
or shutdown. Parser rejection uses existing mapped statuses and closes. Discard the
transport after return, especially after errors or partial writes. There is no retry
or second response after failed I/O. Oversize app responses fail before that response
is written, though earlier responses may already have been sent.

`LoopbackServer::bind(port)` owns a listener restricted to 127.0.0.1; port 0 is disposable.
Successful bind is readiness; `local_addr` returns it. `serve` consumes the listener,
serves one timed connection at a time, and releases sockets on return/error/drop.
`Shutdown::request()` is one-way and shared through clones. Idle accept polling needs
no wakeup request. The server checks stop before reads/dispatch and after handlers/I/O;
an active response finishes, then future buffered requests are not dispatched. Blocking
reads notice stop after their configured timeout. Arbitrary handlers/custom I/O must
terminate themselves. This is cooperative shutdown, not a hard drain guarantee.

Defaults: head 8192 bytes, request/response bodies 256 bytes, 16 requests/connection,
16 accepted connections, five-second read/write timeouts, ten-millisecond accept poll.
Head/request/connection budgets and timeouts must be positive; zero body caps are valid.
HEAD full representations must fit the response cap. App allocation is caller-owned.

### Optional request deadline

By default, timeouts apply to individual socket operations. To bound the elapsed
time available for a request, use
`server.serve_with_request_timeout(&handler, &mut context, limits, &shutdown, Duration::from_secs(2))`.
The duration must be positive. A monotonic clock starts just after accept, includes
idle time and resets only after a complete response flush. Each buffered request
gets its own budget when its sequential turn begins.

Each read and partial write uses the smaller of the remaining time and
`io_timeout`. The server checks elapsed time around I/O, flush and dispatch.
Socket timers have platform-dependent precision. Observed expiry returns
`ServeError::Io` with `TimedOut`, dropping the connection and listener without a
timeout response. An earlier per-operation timeout can return a platform-specific
I/O error. A partial response is possible.

Synchronous handlers consume time but cannot be interrupted. A late handler
can commit a write even if its response never starts. Check state before retrying.
For a custom loop see [Dispatch](../../examples/dispatch/src/main.rs), which owns
a `RequestStream`, checks before dispatch and calls `next_request()` after flush.
Generic `serve_connection` does not manage deadlines or reset a wrapped stream.

## Evidence and scope

`scripts/check` runs the Rust tests and both actual loopback examples.
`scripts/http-serving quickstart` runs the native quickstart in disposable loopback.
Explicit Bazel targets are `//crates/http:http_test`,
`//crates/http_server:http_server_test` and `//examples/http-server:quickstart`;
`scripts/bazel-check` also builds/tests a fresh consumer using the guide's source/files.
The small-app checkpoint passed 95 Cargo tests, 10 native wire cases, 16 native
companion cases, native loopback and the fresh native consumer. See the
[recorded evidence](../../docs/plans/2026-12-20-http-app.md) for exact commits and limits.
These are regression/compiler-verdict checks, not new functional postconditions for
routing, middleware, encoding or sockets. Parser contracts are unchanged.

Bounded input helpers and owned concurrent workers are documented below.
Production transport, TLS, upgrades, streaming and deployment are outside this slice.

The quickstart also demonstrates a fixed synthetic authorization-header check on
`/private` and allowlisted CORS. It rejects duplicate Authorization/Origin values,
never reflects an unchecked Origin or grants credentials, and restricts preflight
to GET and Authorization. This is a policy example, not an authentication system.
The [service plan](../../docs/plans/http-services.md) tracks the remaining slices.

See [typed GET operations](SCHEMA.md) for a shipping quote app with validated
integer parameters, checked JSON responses and generated OpenAPI 3.1.

## Bounded inputs

`raw_query(request, QueryLimits)` returns borrowed name/optional-value pairs;
`decoded_query` returns owned UTF-8 fields. An empty query has zero fields. A nonempty
query retains empty `&` segments, duplicate names/order and missing `=` versus `=`
with an empty value. Split before decoding; percent escapes decode once and `+`
becomes space. No nested/bracket interpretation occurs. The raw byte cap is checked
first, field count next, then decoded name/value bytes in wire order. Invalid escapes,
UTF-8 or a crossed cap fail without returning partial fields. `max_decoded` counts
name/value bytes only, not separators. `raw_query` does not apply the decoded cap.
All limits are inclusive and may be zero; RequestParser already bounds target bytes.

`decode_json_body(request, max_body, decoder)` checks media type before size before
calling the typed decoder exactly once. It requires one Content-Type equal to
application/json, optionally one charset=utf-8 parameter (quoted UTF-8 is accepted),
case-insensitively. Other parameters, repeated Content-Type and all Content-Encoding
are rejected. Errors map to 415 media type, 413 body cap, 400 JSON syntax and 422
application validation. The decoder is caller-owned and must honor those distinctions
and its own allocation/depth limits. The server does not parse JSON itself.
The quickstart reuses the existing bounded Jsonb/EmbedValue implementation from
pack_db; there is no database connection. Its schema/duplicate policy is deliberately
specific to one numeric member. JSON response helpers still label caller bytes.

## Small multipart uploads

The [upload example](examples/upload.rs) accepts one loopback connection with a
two-second elapsed deadline per request. From the repository root, run
`cargo run --offline -p pack_http_server --example upload`. In a second terminal
substitute the printed port below. The expected response is `3 bytes`.

```sh
printf abc | curl -F kind=sample -F 'file=@-;filename=sample.bin' http://127.0.0.1:PORT/upload
```

POST /upload requires kind=sample then one file (422 otherwise). The example
counts bytes without saving or logging them. The wire body cap is 2048 bytes.
The handler caps the entire multipart body at 1024 bytes, two parts, each with
at most 160 header bytes before the blank line and 512 data bytes. All limits
are inclusive. Set the wire cap too, since the server buffers before dispatch.

`multipart::parse(request, limits)` returns ordered borrowed parts, including
repeated names and empty values. No partial result escapes. Missing, duplicate
or unsupported Content-Type or any Content-Encoding gives 415. A malformed
multipart boundary, framing or part gives 400. A crossed budget gives 413.
The first detected error wins. This is a deliberately narrow form-data profile.

- One boundary parameter, optionally quoted, 1–70 ASCII letters, digits, dots,
  underscores or hyphens. CRLF framing, at least one part, no preamble or
  epilogue, optional final CRLF.
- One Content-Disposition per part with form-data, quoted name then optional
  quoted filename. Use the same character set as the boundary, nonempty,
  excluding standalone dot and double dot. No escapes or extra parameters.
  Only printable ASCII part headers. An optional simple Content-Type such as
  application/octet-stream is ignored. Other and duplicate headers fail.
- Treat all metadata and bytes as untrusted. Never use filenames as paths.
  No transfer decoding, text validation, nesting support, file storage or streaming.

For a fresh Cargo consumer copy the example to src/main.rs in a new binary
project with path dependencies on crates/http and crates/http_server under
their package names pack_http and pack_http_server. Pass the built binary to
`python3 scripts/test-http-upload.py BINARY`. The [in-process tests](tests/multipart.rs)
also show how to dispatch a parsed request and check fallback without sockets.

For the pinned native toolchain, from the Pack root run

```sh
work=$(mktemp -d)
scripts/stage "$work/upload" crates/http_server/examples/upload.rs http http_server
rattle-run --proved --threads 3 --build-only -o "$work/server" "$work/upload"
python3 scripts/test-http-upload.py "$work/server"
```

This checks existing contracts in a staged crate. Multipart behavior has executable
tests only. The example trusts the pinned compiler, recorded standard library,
allocator, OS sockets and clock. It adds no foreign parser or proof assumptions.

## Owned concurrent workers

`serve_concurrent(workers, limits, &shutdown, request_timeout)` consumes 1..32 owned
(handler, context) pairs and joins every worker before return. Each worker mutates
only its own context; use explicit shared state when needed. Nonblocking admission
shares one global accepted-connection cap and has no application queue. Busy workers
leave backpressure to the OS backlog; clients can wait or be refused.

The calling thread closes admission during cooperative shutdown, then drains active
responses and joins. Buffered future requests are not dispatched. Socket timeouts and
a required elapsed request budget bound I/O; handlers and context destructors must
cooperate and cannot be preempted. Client I/O failures are isolated and counted;
application/configuration/listener errors stop all workers. Startup is not atomic and
panics are outside typed recovery. Contexts are consumed and dropped on success or
error. The [full contract and acceptance](../../docs/plans/http-concurrency.md) explains
error precedence, counters and native panic limits. Sequential methods are unchanged.
