# Rattle Pack

[![Check](https://github.com/jrusso1020/rattle-pack/actions/workflows/check.yml/badge.svg?branch=main)](https://github.com/jrusso1020/rattle-pack/actions/workflows/check.yml) · [Releases](https://github.com/jrusso1020/rattle-pack/releases) · [Contribute](CONTRIBUTING.md) · [Report a security issue](SECURITY.md)

Open source libraries for [Anthropic’s Rattle](https://github.com/anthropics/rattle). Build an HTTP service with [pack_http](crates/http) and [pack_db](crates/db), test it with seeded inputs and scripted I/O, or follow a request through [Dispatch](examples/dispatch). All libraries build from this repository and the standard library.

Independent research preview. Use disposable environments and synthetic data. The HTTP subset and PostgreSQL client are unsuitable for production. Check the [database guide](docs/database-compatibility.md) for connection options and tested PostgreSQL versions.

Local documentation pilot: [build and open the HTTP package guide](docs/packages/README.md), including native installation, a runnable app and generated Rust-compat reference.

## Try one library

With Git and stable Rust installed, run the HTTP example offline after cloning.

```sh
git clone https://github.com/jrusso1020/rattle-pack.git
cd rattle-pack
cargo run --offline -p pack_http --example pipeline
```

Expect `Two HTTP requests, one body split across reads.` [Read the example](crates/http/examples/pipeline.rs) or [pick another library](#pick-a-library). Cargo runs the compatibility build. The Rattle workflow below checks proofs.

## See it work

| Start here | What to look for | Run from the repository root |
| --- | --- | --- |
| [Dispatch](examples/dispatch) | Filter a board, move a ticket and inspect the framed history. | `scripts/showcase console` |
| [Dispatch walkthrough](examples/dispatch#trace-a-read) | Follow typed queries through a cross-project inbox and check transactions against PostgreSQL. | `scripts/showcase dispatch` |
| [Notes service](examples/notes) | Follow a request through validation, a bound SQL query and a response. Verify storage independently and see what happens when the database stops. | `scripts/showcase notes` |
| [Stream lab](examples/stream-lab) | Shrink a 256-byte failure to two bytes, replay it in another process and test the repair across 115,200 combinations. Then exercise HTTP with the same tools. | `scripts/showcase lab` |

```sh
scripts/showcase
```

This runs all three [examples](examples) noninteractively with proof checking. It needs Docker with Linux amd64 and AVX2 support, Bash, Python 3.8+, curl, tar and a SHA-256 utility. Allow several GB for the pinned [community compiler and library evidence](docs/verification.md#rattle-on-linux) (1.13 GiB download) and container images. PostgreSQL runs on isolated loopback with synthetic data and no published ports. The script removes the containers on exit.

For a quick offline run with stable Rust, try `cargo run --offline -p pack-demo`. Replay the failure with `cargo run --offline -p pack-demo -- --replay v1/0/0/0`. Use the Rattle path above for proof checking.

## Pick a library

| Library | What it gives you | Smallest example |
| --- | --- | --- |
| [pack_http](crates/http) | Bounded HTTP/1.1 request parsing and response encoding | [Parse pipelined requests](crates/http/examples/pipeline.rs) |
| [pack_db](crates/db) | Typed models, queries, writes, associations, migrations and PostgreSQL transactions | [Define a schema offline](crates/db#try-a-schema) |
| [pack_config](crates/config) | Typed startup settings from explicit files and environment variables | [Load settings](crates/config/examples/settings.rs) |
| [pack_check](crates/check) | Seeded property checks, shrinking, replay and first-difference diagnostics | [Reduce a failure](crates/check/examples/shrink.rs) |
| [pack_iotest](crates/iotest) | Scripted streams, exhaustive bounded fault schedules and minimization | [Retry a short transfer](crates/iotest/examples/short_io.rs) |
| [pack_log](crates/log) | Bounded structured events with contextual fields and redaction | [Log one request](crates/log/examples/structured.rs) |
| [pack_telemetry](crates/telemetry) | Bounded local metrics and Prometheus text | [Record a request](crates/telemetry/examples/metrics.rs) |
| [pack_frame](crates/frame) | Incremental decoding of length-prefixed frames with a payload limit | [Read across fragments](crates/frame/examples/fragments.rs) |

### Building a database-backed service

Add [pack_db](crates/db) as the only database dependency. Declare [a typed model](crates/db/examples/models.rs), start with [a transaction](crates/db/examples/transaction.rs) or follow [Dispatch’s store](examples/dispatch/src/store.rs) from a typed filter to a page of tickets and their projects.

| Database task | Run from the repository root |
| --- | --- |
| [Validate a loan form](crates/db/examples/models.rs) offline | `cargo run --offline --example models` |
| [Receive a parcel](crates/db/examples/fields.rs) with [mapped enums](docs/database.md#mapped-enums), [custom fields](docs/database.md#custom-fields), a [route grid](docs/database.md#postgresql-arrays) and [JSONB instructions](docs/database.md#jsonb-documents) | `scripts/showcase fields` |
| [Upgrade a schema](docs/database.md#schema-migrations), recover from failed DDL, [link records by UUID](docs/database.md#uuid-keys-and-relationships) and [store cover bytes](docs/database.md#binary-fields) | `scripts/showcase migrations` |
| [Join related records](crates/db/examples/lending.rs), [share books across shelves](docs/database.md#mixing-uuid-and-integer-keys) and reject a stale deletion | `scripts/showcase lending` |
| [Save a playlist and its tracks](crates/db/examples/nested.rs) or [edit album credits by UUID](docs/database.md#nested-writes-with-uuid-keys) in one transaction | `scripts/showcase nested` |
| [Import and audit inventory](crates/db/examples/bulk.rs) in resumable batches with [automatic timestamps](docs/database.md#automatic-timestamps) | `scripts/showcase bulk` |
| [Update prices under contention](crates/db/examples/upserts.rs) and [rank suppliers or pick the cheapest quote per SKU](docs/database.md#grouped-reports) | `scripts/showcase upserts` |
| [Set room hours](crates/db/examples/constraints.rs) and [prevent overlapping reservations](docs/database.md#postgresql-ranges) | `scripts/showcase constraints` |
| [Claim jobs from competing workers](crates/db/examples/locks.rs) with row locks and timeouts | `scripts/showcase locks` |
| [Keep a responder on call](crates/db/examples/isolation.rs) when two people try to sign off at once | `scripts/showcase isolation` |
| [Edit a note](examples/notes/src/model.rs) and save its revision together | `scripts/showcase notes` |
| [Track tickets](examples/dispatch/src/store.rs) across projects and handle conflicting edits | `scripts/showcase dispatch` |

[Notes](examples/notes/src/schema.rs) and [Dispatch](examples/dispatch/src/schema.rs) use the same migration API. See the [PostgreSQL feature checklist](docs/database-roadmap.md) for supported operations and gaps, or learn [how to add another driver](docs/database.md#adding-a-driver).

## Write a property

```rust
use pack_check::{check, replay, Config};
use pack_frame::{encode, Decoder};

fn main() {
    let config = Config::default();
    let result = check(config, |payload: &[u8]| {
        let wire = match encode(payload, 64) {
            Ok(bytes) => bytes,
            Err(_) => return false,
        };
        let mut decoder = Decoder::new(64);
        let mut messages = Vec::new();
        for chunk in wire.chunks(3) {
            if decoder.push(chunk, &mut messages).is_err() {
                return false;
            }
        }
        decoder.finish().is_ok() && messages.len() == 1 && messages[0].as_slice() == payload
    });
    if let Err(failure) = result {
        assert_eq!(replay(config, failure.case), Some(failure.original));
        panic!("counterexample: {:?}", failure.shrunk);
    }
}
```

Return `false` for a failed property so it can shrink. A panic aborts the test. Keep the seed, length cap, case count and package revision with a failure report.

## Use a package

For a local Bazel consumer with sibling checkouts, add these entries to `MODULE.bazel`. The upstream checkout needs a built compiler.

```starlark
bazel_dep(name = "rattle")
local_path_override(module_name = "rattle", path = "../rattle/rattle")
bazel_dep(name = "rattle_pack")
local_path_override(module_name = "rattle_pack", path = "../rattle-pack")
```

Add just the targets you use to your Rattle rule's `deps` alongside `@rattle//library/std`.

```starlark
"@rattle_pack//crates/check:pack_check",
"@rattle_pack//crates/iotest:pack_iotest",
"@rattle_pack//crates/frame:pack_frame",
"@rattle_pack//crates/http:pack_http",
"@rattle_pack//crates/db:pack_db",
```

For Cargo, keep the default `rust-compat` feature enabled and use a path dependency like `pack_check = { path = "../rattle-pack/crates/check" }`. See the [Notes manifest](examples/notes/Cargo.toml) for a consumer combining HTTP and database packages.

## What is proved?

The [proof coverage table](docs/verification.md#functional-coverage) separates theorems from executable checks. For example, the frame decoder produces the same state and messages for any partition of the same bytes. The search proofs give local guarantees under callback contracts and attempt budgets. The HTTP proofs connect bounded framing to the concrete parser for the documented HTTP/1.1 request subset. Model validation and PostgreSQL wire helpers have their own contracts. The services, SQL and rollback behavior are integration-tested.

Run `scripts/check` for the offline Rust suite. Use `scripts/showcase ci` for the Rattle examples, deliberate proof failures and the database round trip. The [Bazel gate](docs/verification.md#separate-crates) also builds separate packages and runs the property above in a fresh consumer.

## Join in

[Report a bug or propose an API](https://github.com/jrusso1020/rattle-pack/issues/new/choose), read the [contribution guide](CONTRIBUTING.md), or [report a vulnerability privately](SECURITY.md).

[MIT license](LICENSE) · [Code of conduct](CODE_OF_CONDUCT.md) · [Roadmap](docs/roadmap.md) · [Data layer design](docs/database.md)

## Small-app HTTP server

[`pack_http_server`](crates/http_server) adds opt-in HTTP routing with named params,
404/405 and Allow, function middleware, explicit typed-error recovery, text/JSON
representation helpers, bounded header/query/typed-input seams and sequential or
owned-worker loopback serving. The quickstart adds elapsed deadlines and bounded
structured request correlation. `pack_http` remains the wire layer.
Follow the [native quickstart](examples/http-server/README.md) to register health and
parameterized routes in a fresh consumer, run the automated loopback flow and stop it.
Notes retains its existing routing profile and TCP loop.

The [current milestone plan](docs/plans/2026-12-20-http-app.md) records exact coverage,
compatibility choices and limitations. These checks add no new proof/security guarantee.

For a concurrent database-backed example, run [`scripts/stock-service`](examples/stock-service/README.md):
two workers own bounded on-demand transaction leases, reserve stock atomically and
demonstrate health, rollback/recovery and cooperative drain against disposable PostgreSQL.
This is a separate preview example; it does not add persistent DB pooling or a production guarantee.

For bounded outbound calls, [pack_http_client](crates/http_client) provides an explicit
resolved-address HTTP client with request/response caps, elapsed budgets and no automatic
redirects or retries. Run `scripts/http-client` against its local mock upstream. HTTPS
is rejected until a separate native TLS-verification milestone; this is a preview.
