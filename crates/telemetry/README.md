# pack_telemetry

Design targets and implementation order

1. Follow [OpenTelemetry instruments](https://opentelemetry.io/docs/specs/otel/metrics/api/) and [SDK cardinality limits](https://opentelemetry.io/docs/specs/otel/metrics/sdk/) with monotone counters, last-value gauges, explicit histogram buckets and a hard series cap. Count dropped observations separately. Use [Prometheus client conventions](https://prometheus.io/docs/instrumenting/writing_clientlibs/) and [text format](https://prometheus.io/docs/instrumenting/exposition_formats/) for first export.
2. Like [Rails Notifications](https://api.rubyonrails.org/classes/ActiveSupport/Notifications.html), measure completed work with monotonic time. Get the registered template at handler selection, including mount prefixes. Never key series by target, identifiers, user fields or error text.
3. Carry explicit [W3C traceparent](https://www.w3.org/TR/trace-context/) contexts through Notes and correlate structured HTTP and driver events. Keep telemetry failures independent of application results.

Non-goals include global collectors, arbitrary labels, background threads, implicit propagation, full SDK compatibility and OTLP without verified transport. No network dependency. Ordinary Rust source for Rattle with behavior tests only. No functional proofs claimed.
