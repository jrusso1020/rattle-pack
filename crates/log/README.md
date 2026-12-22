# pack_log

Write one structured event per line to any synchronous `std::io::Write`.
No global setup, background task or external dependencies.

## Quickstart

From the repository root, run `cargo run --offline -p pack_log --example structured`
for the compatibility build. With the pinned Linux Rattle tools on PATH:

```sh
work=$(mktemp -d)
scripts/stage "$work/structured" crates/log/examples/structured.rs log
rattle-run --proved --threads 3 "$work/structured"
```

Add `//crates/log:pack_log` to a native Bazel target in this workspace.
The example emits two records for request 17. Change `Format::Json` to
`Format::Text` for readable key=value output. The example uses fixed times
for reproducibility. Supply elapsed microseconds from a process-wide origin
or Unix microseconds consistently.

## Choosing what crosses the boundary

* Use static messages and component names. Supply context once with `with`,
  then change component on a copy. The context slice and strings must outlive
  that copy. Event fields need only live through the call.
* `Field::Secret("customer")` emits a marker without accepting the value.
  As a backstop, ASCII case-insensitive key substrings password, passwd, secret,
  authorization, cookie, token, api_key, api-key, apikey, credential and
  private_key redact every value type. This can overmatch. It cannot identify
  arbitrary private data in messages, keys or other values. Omit bodies,
  headers, SQL, bind values and raw errors.
* Keys are 1–64 ASCII letters, digits, underscores, dots or hyphens. Exact
  duplicates and time_us, level, component and message are rejected.
  At most 32 combined fields, 1024 UTF-8 bytes per rendered input string,
  8192 encoded bytes including LF. Validation rejects the entire record.
* Check `enabled` before expensive work. Filtered events return `Ok(false)`.
  `Ok(true)` means write_all succeeded. The sink owner handles flushing and
  durability. A sink may block or fail after a prefix. Count failures outside
  the logger and retire damaged streams. Never retry business operations.
  Share immutable configuration, serialize a shared sink across the whole call
  or give each worker its own writer.

## Evidence

The native contracts cover inclusive numeric filtering, the 8192-byte
predicate and classification of ASCII controls below 32, quote and backslash.
Record construction, enum ranking, escaping, redaction and sink behavior
are runtime checks. No proof of whole-record confidentiality or atomic I/O.
