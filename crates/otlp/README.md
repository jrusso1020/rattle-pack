# pack_otlp

Send completed spans to a trusted OTLP/HTTP JSON receiver using
[pack_https_client](../https_client). Opt-in Linux Cargo workspace, requiring
OpenSSL 3 development files, a C compiler and ar. No changes to the standalone
[pack_telemetry](../telemetry) dependency graph.

## Try it locally

From the repository root run `python3 crates/otlp/check.py`. It builds
[the complete example](examples/local.rs) as a fresh offline consumer. The test
creates a temporary local CA and TLS receiver, checks synthetic spans and exercises
a wrong hostname, partial acceptance, a 503 response and a stall. No external
collector or credentials required.

For a project next to this checkout add the following dependency.

```toml
[dependencies]
pack_otlp = { path = "../rattle-pack/crates/otlp" }
```

At startup choose a trusted HTTPS origin, an authorized IP and a local PEM root
file. The origin supplies SNI and the certificate identity. No DNS lookup, path,
userinfo, query, redirect or plaintext fallback. The exporter sends only to
`/v1/traces`. Pass None for no authorization or a bare bearer token (1–1024
bytes) from a trusted secret source. The worker retains it in memory, with no
zeroization guarantee. It appears only in the Authorization header on the wire.

```rust
use pack_otlp::{exporter, Bounds, Context, Operation, Recorded};
use std::time::Duration;

fn example(roots: &str) -> Result<(), pack_otlp::Error> {
    let bounds = Bounds { capacity: 256, batch: 32, timeout: Duration::from_secs(2) };
    let (recorder, mut worker) = exporter(
        "https://collector.test:4318", "127.0.0.1".parse().unwrap(), roots, None, bounds,
    )?;
    // Synthetic IDs and timestamps for this example only.
    let span = Context::root([1; 16], [2; 8], true).unwrap();
    let start = 1_800_000_000_000_000_000;
    let outcome = recorder.record(&span, None, Operation::HttpServer, start, start + 900, false);
    assert_eq!(outcome, Recorded::Queued);
    // Run on your export thread, outside request handling.
    std::thread::spawn(move || worker.flush()).join().unwrap().map_err(|f| f.error)?;
    Ok(())
}
```

## Delivery contract

- Clone the recorder into request handlers. Supply fresh IDs from your existing
  trace context, optional parent, Unix nanoseconds and a failure flag. Operations
  have fixed names. No arbitrary attributes, SQL, body, route, user or error text.
  Unsampled and invalid spans never enter the queue.
- Capacity is 1–4096 spans plus one in-flight batch of 1–128 spans bounded by
  capacity. Recording never waits for queue space. Count Full and Closed outcomes
  locally. Failure to record should never change the application result.
- Move the worker to one dedicated thread. Call flush on your schedule. Each call
  consumes at most one batch. At shutdown stop producers, then drain until zero
  within your shutdown budget. Dropping the worker discards queued spans.
- Timeout is 1 ms–30 s for the entire HTTPS exchange, excluding local startup,
  queue residence and rendering. No automatic retry. A failure reports the batch
  count and a redacted category. Delivery can be uncertain. Never replay the
  application operation.
- Only HTTP 200 with a single application/json Content-Type and either
  `{}` or `{"partialSuccess":{}}` confirms success. JSON whitespace between tokens
  is allowed. Nonempty partialSuccess messages (even warnings or explicit zero
  counts), malformed JSON and unknown fields are conservatively unconfirmed. The response body is
  never returned to the caller.

## Scope and evidence

The [OTLP JSON mapping](https://opentelemetry.io/docs/specs/otlp/) defines hex
identifiers, numeric enums and quoted nanoseconds. The
[Go processor](https://pkg.go.dev/go.opentelemetry.io/otel/sdk/trace#BatchSpanProcessorOptions)
and [Rust processor](https://docs.rs/opentelemetry_sdk/latest/opentelemetry_sdk/trace/struct.BatchSpanProcessor.html)
informed the bounded queue and separate worker. This subset leaves scheduling to
the caller and omits SDK retries, resource configuration and compression.
The [exporter specification](https://opentelemetry.io/docs/specs/otel/protocol/exporter/)
covers the wider protocol. Local tests exercise Cargo runtime behavior through
the existing OpenSSL bridge. The optional native target below has no adapter-specific theorem.

## Reproduce the upstream Collector check

Use the official [Collector core release v0.120.0](https://github.com/open-telemetry/opentelemetry-collector-releases/releases/tag/v0.120.0)
for Linux amd64. The archive `otelcol_0.120.0_linux_amd64.tar.gz` matched the
[upstream checksums](https://github.com/open-telemetry/opentelemetry-collector-releases/releases/download/v0.120.0/opentelemetry-collector-releases_otelcol_checksums.txt)
with SHA-256 `542120312dd55a68239aef9e28a8516ff5024e92c9b58679511c0adcf4511694`.
The extracted executable reports **0.120.1** and the receiver logs v0.120.0.
The optional check verifies the executable SHA-256
`c729697d220edd302d4be1465092a5c8f6a4e72a9f7c42f1cf020a079f97feb1`
before launch. Supply that local executable with Python 3.11 or newer.

```sh
python3 crates/otlp/check.py --otelcol /path/to/otelcol
```

The check builds one fresh consumer. The Collector listens on an ephemeral
IPv4 loopback port with a temporary TLS certificate. Only the detailed debug
exporter runs, with internal metrics disabled. The same consumer also exercises
negative responses against the local fixture. No downloads occur during the check.

Observed HTTP 200 with application/json and `{"partialSuccess":{}}`.
[OTLP partial success](https://opentelemetry.io/docs/specs/otlp/#partial-success-1)
treats an empty partial success message as a full acknowledgment. The two
batches produced two and one spans, followed by an empty flush. The Collector
decoded trace `01010101010101010101010101010101` in scope `pack_otlp`.

| Operation | ID | Parent | Kind | Status |
| --- | --- | --- | --- | --- |
| http.server | 0202020202020202 | root | Server | Unset |
| db.client | 0303030303030303 | 0202020202020202 | Client | Error |
| http.client | 0404040404040404 | 0202020202020202 | Client | Unset |

## Manual native target

The manual Bazel target follows the [HTTPS workflow](../../.github/workflows/https.yml).
Use its pinned Bazel 9.3.1 and Rattle 3237c1496 checkout with checked library
evidence installed. From the repository root with RATTLE_ROOT pointing to the
prepared Rattle module, run in Bash with pipefail enabled.

```sh
bazel build --override_module=rattle="$RATTLE_ROOT" --define checked=take \
  --jobs=2 --sandbox_default_allow_network=false //crates/otlp:local
client=bazel-bin/crates/otlp/local
awk '/^axiom / {print $2}' "$client.verdict.axioms" | LC_ALL=C sort | \
  diff -u <(printf 'pack_https_client::bridge::pack_tls_%s,\n' close connected free_roots roots start step) -
python3 crates/otlp/check.py --binary "$client" --otelcol /path/to/otelcol
```

The six named HTTPS bridge imports are trusted premises. The target adds no
foreign code or premises. Native compilation and its actual verdict remain
unverified here. The Collector evidence above is from Cargo. It establishes
runtime behavior for these cases only.
