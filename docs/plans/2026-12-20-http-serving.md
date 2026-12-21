# Bounded sequential HTTP serving

Status: Implemented and validated through Rust and native loopback entry points.

## Goal and boundaries

Build a reusable per-connection `Read + Write` seam and an owned IPv4 loopback
listener above Handler and `pack_http`. Bound head bytes, request and response body
bytes, requests per connection and accepted connections. Require positive socket
operation timeouts and an idle accept poll interval. Keep the parser subset intact.

Shutdown is cooperative: stop idle polling and future dispatch, finish the current
response, then release the owned listener. Arbitrary handlers cannot be forcibly
cancelled. There is no total request deadline, public listener, concurrent worker
pool, database integration, TLS or production deployment in this milestone.

## Architecture and failure review

- Validate positive head/request limits; zero body caps are useful and supported.
- Read fixed buffers, preserve unread pipeline suffixes and dispatch requests in order.
  A declined handler becomes an empty 404; parser rejection uses the wire-layer policy.
- Keep full HEAD representation until encoding. Reject oversized app responses before
  writing any bytes. Propagate typed handler and transport errors without retrying.
- Flush each complete response before reading again. A failed write/flush cannot trigger
  a second handler or a replacement response on the failed transport.
- Check a shared shutdown flag before reads/dispatch, after handlers and at I/O errors.
  Do not dispatch buffered requests after stop. Generic blocking I/O remains caller-owned;
  the socket wrapper installs per-operation timeouts.
- Own a nonblocking 127.0.0.1 listener, poll accept, then handle one timed connection at
  a time. Count every accepted socket, including clean EOF, against the budget.
- Print the bound address as readiness; a separate startup probe would consume budget.

## Acceptance and evidence

Synthetic tests cover short/interrupted I/O, empty EOF, pre-cancel, post-read and
post-handler cancellation, head/body/response/request limits, typed handler errors,
read timeout, WriteZero and BrokenPipe on flush. Rust thread tests cover idle and
keep-alive cancellation plus invalid configuration. Native lifecycle evidence uses
the real executable, not an inferred translation of thread tests.

The DB-free loopback harness checks deterministic startup/stop, GET/HEAD lengths,
valid pipelines, requested and budget close, body/head limits and connection budgets.
It verifies that a buffered request after `/stop` is never dispatched and that shutdown
releases the listener. Response parsing requires exact status tokens and rejects
ambiguous duplicate fields.

Run `scripts/check` and `scripts/http-serving` from the repository root. The native
helper uses the pinned compiler and isolated disposable containers, with no published
ports or database. Configure its documented toolchain variables for your environment.
Bazel targets are `//crates/http_server:http_server_test` and
`//crates/http_server:server_loopback`; `scripts/bazel-check` runs the socket harness.

These Rust/native lifecycle and synthetic I/O checks passed. The later integrated
package gate also passed; see the app checkpoint. Native proof-enabled compilation
and existing wire contracts do not establish a new functional proof of the serving
loop or cancellation. Limits remain per operation; slow traffic has no overall deadline.

## Next steps

Specify optional total deadlines and mounted-router semantics with acceptance cases
before implementation. Keep transport errors fail-fast, maintain explicit application
error policy and preserve all existing regression and native consumer gates.
