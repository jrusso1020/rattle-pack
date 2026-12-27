# Standalone event stream writer

`pack_http_server::sse::write` is an opt-in HTTP/1.1 transport primitive. It
owns the sole TCP socket after the caller has parsed and admitted a GET or
HEAD. No route, listener, middleware, authentication or dispatch behavior
changes. Do not match a raw path ahead of the router, take a second handle to
a running connection, or use this writer to skip a guard. Existing handlers
still return buffered responses. Integration with them is deferred.

## Run the progress example

From the checkout root, run the [example](examples/events.rs).

```sh
cargo run --locked --offline -p pack_http_server --example events
```

In another terminal, use the port printed after `Ready 127.0.0.1`.

```sh
curl --no-buffer http://127.0.0.1:PORT/events
```

Expect three independently flushed updates, about 250 ms apart.

```text
data: progress=0

data: progress=50

data: progress=100

```

The demo waits for one connection on loopback. A three-second deadline begins
at accept. It reads one request with a 2048-byte head cap and zero body cap,
serves public synthetic data only, then exits. Restart for each request.
Try `curl --head` for headers only. Other methods and targets get 404.
Malformed requests and read errors close the demo connection. It does not
process pipelined requests. There is no application router on this socket.

To use a fresh Cargo project, copy the example to src/main.rs and add path
dependencies on pack_http and pack_http_server under crates/http and
crates/http_server. With the pinned Rattle tools on PATH, the staged equivalent
from the checkout root is

```sh
work=$(mktemp -d)
scripts/stage "$work/events" crates/http_server/examples/events.rs http http_server
rattle-run --proved --threads 3 --build-only -o "$work/server" "$work/events"
"$work/server"
```

## Producer contract

For an already admitted request with a caller-owned socket, deadline and
Shutdown, a finite producer can send one event as follows.

```rust
use pack_http_server::sse::{write, Limits};

let limits = Limits { deadline, max_events: 16, max_event_bytes: 256 };
let mut update = Some(String::from("ready"));
let result = write(socket, &request, limits, &shutdown, |_| Ok(update.take()));
```

- Set a monotonic deadline at admission, including earlier work in the budget.
  The writer checks cancellation and remaining time before and after production
  and each socket write. Socket timeouts use the remaining budget. A blocked
  syscall can delay cancellation until timeout. OS precision varies. Supply a
  finite realistic budget. Production and destructors must cooperate. Bound
  waits using `control.remaining()` and check again during longer work.
- The writer sends fixed 200, event-stream, no-store, chunked and close
  headers. HEAD ends there without polling. GET flushes one UTF-8 data line
  and blank line per chunk. CR and LF are rejected. Payload length counts
  bytes before framing. The configured cap may be zero through 65536. Producer
  allocations are caller-owned. There is no queue, replay, ID or retry policy.
- The event count must be positive. None finishes normally. The last permitted
  event finishes with End::EventLimit without an extra producer call. Both
  GET outcomes send the zero chunk. Errors, cancellation and expiry stop further
  output and drop the socket. A prefix or even the final write may already
  have reached the peer. Never send a replacement response. Clients should
  expect EventSource reconnection behavior on closure. Call `close()` on
  the client after the final update if the feed is finite.
- The writer holds one payload and its encoded chunk at a time. Producer
  memory and execution time are application responsibilities. Shutdown
  cannot retract bytes already written or interrupt a blocked producer.
  A disconnect is observed only when transport I/O reports failure.
- Run `cargo test --locked --offline -p pack_http_server --test sse` for
  [real loopback cases](tests/sse.rs). These are executable checks. No new
  functional proof covers event encoding, application callbacks or I/O. Trust
  boundaries include the compiler, standard library, allocator, clock and OS.

## Before integrating with buffered routes

Keep admission behind the same dispatcher and guards. Coordinate a typed
outcome distinguishing decline, buffered response and admitted stream. Only
decline can fall through. Preserve explicit HEAD priority, 405, Allow and
mounted params. Carry the original elapsed deadline into the transport.
Respect existing header validation and reserved framing fields before writing.

For telemetry, forward `handle_selected` through wrappers and report the registered
winning pattern once. Record stream completion or truncation separately from
HTTP admission. Never label telemetry with payloads, credentials or raw paths.

For protected routes, extend `Protected` admission to authorize before commitment, including
HEAD. Preserve challenge, no-store and fail-closed denial. Bound stream life
by grant expiry, recheck policy and trusted time before emission, and close
on failure. Do not keep bearer bytes or add query tokens. The standalone
writer cannot enforce these policies. Protected streaming requires that
future admission and emission integration.
