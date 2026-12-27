# pack_telemetry

Design targets and implementation order

1. Follow [OpenTelemetry instruments](https://opentelemetry.io/docs/specs/otel/metrics/api/) and [SDK cardinality limits](https://opentelemetry.io/docs/specs/otel/metrics/sdk/) with monotone counters, last-value gauges, explicit histogram buckets and a hard series cap. Count dropped observations separately. Use [Prometheus client conventions](https://prometheus.io/docs/instrumenting/writing_clientlibs/) and [text format](https://prometheus.io/docs/instrumenting/exposition_formats/) for first export.
2. Like [Rails Notifications](https://api.rubyonrails.org/classes/ActiveSupport/Notifications.html), measure completed work with monotonic time. Get the registered template at handler selection, including mount prefixes. Never key series by target, identifiers, user fields or error text.
3. Carry explicit [W3C traceparent](https://www.w3.org/TR/trace-context/) contexts through Notes and correlate structured HTTP and driver events. Keep telemetry failures independent of application results.

Non-goals include global collectors, arbitrary labels, background threads, implicit propagation, full SDK compatibility and OTLP without verified transport. No network dependency. Ordinary Rust source for Rattle with behavior tests only. No functional proofs claimed.

## Try it

From the checkout run `cargo run --offline -p pack_telemetry --example metrics`.
A neighboring Cargo project can use this dependency.

```toml
[dependencies]
pack_telemetry = { path = "../rattle-pack/crates/telemetry" }
```

The [example](examples/metrics.rs) uses only the public API. Own one registry per sequential process or synchronize access yourself. Pick a capacity of 1–4096 series. Use static lowercase metric names starting with a letter and containing only letters, digits and underscores (64 bytes maximum). Reserve `http_server_duration` for the HTTP helper. Instrument types cannot change. Failed writes return false and increment `pack_dropped_total`. Existing series remain writable at capacity. Unsigned aggregates saturate. Snapshots copy the current state without resetting it.

Pass monotonic microsecond ticks to `Registry::http` and map the selected pattern to a static template from your application. Never pass raw targets. Methods outside the supported set collapse to OTHER. Status codes use classes. Histogram buckets are cumulative and inclusive. The count is also the request counter. Use `Registry::prometheus` for a pull response.

Use `Context::extract` with all traceparent values, `child` with a fresh random span ID, and `inject` for the next outbound request. Extraction accepts one lowercase version 00 value and retains the sampled bit. Invalid and duplicate headers yield None. The caller supplies nonzero, unique random IDs and chooses whether to trust incoming sampling. There is no tracestate or baggage handling.

See [Notes](../../examples/notes#local-telemetry) for the HTTP and database integration.

For opt-in HTTPS trace export, see [pack_otlp](../otlp). It runs in a separate Cargo workspace.
