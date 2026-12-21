# Native small-app quickstart

This complete [main.rs](src/main.rs) registers GET `/health`, GET `/hello/:name`,
POST `/echo`, a controlled application-error example and POST `/stop`. It uses
`Dispatcher::http`, function middleware and explicit typed recovery. No database,
framework dependency, JSON parser or external listener is involved.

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
python3 "$PACK/scripts/test-http-quickstart.py" bazel-bin/quickstart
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

## Limits and verification

The example uses `ServerLimits::default`: 8192-byte request heads, 256-byte request
and response bodies, 16 requests per connection, 16 accepted connections, five-second
per-operation I/O timeouts and ten-millisecond accept polling. Body limits apply before
handler execution. HEAD representations must fit the response cap. Shutdown is shared,
one-way and cooperative; an arbitrary handler cannot be forcibly cancelled. There is
no overall request deadline, concurrency, TLS, mounting or production deployment here.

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
See the [milestone plan/evidence](../../docs/plans/2026-12-20-http-app.md).
