# Typed shipping quotes

The [shipping app](examples/shipping.rs) maps validated query parameters to a
Parcel and returns a Quote. One set of GET declarations supplies the router,
response checks and OpenAPI 3.1 document. From the repository root, run

```sh
cargo build --locked --offline -p pack_http_server --example shipping
target/debug/examples/shipping --openapi > /tmp/shipping-openapi.json
python3 scripts/test-http-schema.py target/debug/examples/shipping
target/debug/examples/shipping
```

On another terminal, use the printed port once. The demo accepts one loopback
connection with a two-second elapsed deadline per request.

```sh
curl 'http://127.0.0.1:PORT/quote?grams=500'
```

Expect `{"cents":250}`. On /bulk the minimum and default number of copies are
both five, so the same weight gives 1250 cents. The formula and amounts are
synthetic. The CLI prints the contract without opening a listener.

## Declare an operation

Implement `schema::Operation` with application-owned Input and Output types.
Use `input` to read declared values by name, `run` for the typed calculation and
`output` to name the result fields. Register with `get::<Shipping>` and pass all
declarations to `build(title, version, routes)`. A successful build returns a
Dispatcher and a deterministic document in declaration order. The dispatcher
retains HTTP-aware HEAD, Allow and fallthrough behavior. Only explicit GET
operations appear in the document. There is no global registration.

The supported profile covers 1–16 unique literal paths up to 96 bytes, each
with 0–8 query parameters and 1–8 required JSON result properties. Names,
path segments and title use 1–48 ASCII letters, digits, underscores or hyphens.
Version permits dots between such segments within 48 bytes. Duplicate names
within a query or response, invalid ranges and out-of-range defaults reject
the entire build. This restricted alphabet permits direct JSON emission.

- Values are unsigned decimal integers through u32::MAX with inclusive bounds.
  None means required. Some supplies the runtime value only for an absent
  parameter and adds a schema default. Empty, missing required, unknown,
  repeated, nondecimal and out-of-range fields return 422.
- The existing decoder first limits raw query bytes to 1024, fields to eight
  and decoded bytes to 512. Decode errors and exceeded budgets return 400.
  Wire rejection can occur sooner and close the connection.
- Success returns a closed JSON object. Missing, extra, repeated or out-of-range
  output fields and failed input adapters return empty 500 responses. Adapter
  code controls its own allocations and must terminate. It can mis-map names,
  panic or perform side effects. Response validation cannot undo those effects.
- Choose a server response budget for the largest encoded result. Eight fields
  with 48-byte names and ten-digit values need up to 497 bytes, above the
  default 256. The demo fits the defaults.

The profile describes query inputs and flat numeric outputs only. It ignores
request bodies and provides no inference, nested objects or arbitrary JSON codec.

## Independent consumer and evidence

Copy the example into src/main.rs in a new Cargo binary with a path dependency
on pack_http_server. Build offline and pass the binary to the same Python
harness. For a staged native check with the pinned toolchain, run

```sh
work=$(mktemp -d)
scripts/stage "$work/shipping" crates/http_server/examples/shipping.rs http http_server
rattle-run --proved --threads 3 --build-only -o "$work/server" "$work/shipping"
python3 scripts/test-http-schema.py "$work/server"
```

Existing parser contracts remain in scope for the proof-enabled build. The
schema generator, adapters, output checks and socket behavior have executable
tests only. The app trusts the pinned compiler, recorded standard library,
allocator, clock and sockets. No new foreign code or proof exceptions are needed.
