# Rattle Pack

[![Check](https://github.com/jrusso1020/rattle-pack/actions/workflows/check.yml/badge.svg?branch=main)](https://github.com/jrusso1020/rattle-pack/actions/workflows/check.yml) · [Releases](https://github.com/jrusso1020/rattle-pack/releases) · [Contribute](CONTRIBUTING.md) · [Report a security issue](SECURITY.md)

Six open source libraries for [Anthropic’s Rattle](https://github.com/anthropics/rattle) cover HTTP, PostgreSQL, data modeling, property testing, I/O fault injection and streaming frames. Use one package on its own or follow a request through [Dispatch](examples/dispatch), a PostgreSQL-backed issue tracker. Each library depends only on the standard library.

Independent research preview. Use disposable environments and synthetic data. The HTTP subset and trust-only PostgreSQL client are unsuitable for production.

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
| [Dispatch](examples/dispatch) | Move tickets on an interactive board, reject a stale edit and inspect the framed history. | `scripts/showcase console` |
| [Dispatch walkthrough](examples/dispatch#break-the-second-write) | Force a failed history insert and check that the ticket update rolls back too. | `scripts/showcase dispatch` |
| [Notes service](examples/notes) | Follow a request through validation, a bound SQL query and a response. Verify storage independently and see what happens when the database stops. | `scripts/showcase notes` |
| [Stream lab](examples/stream-lab) | Shrink a 256-byte failure to two bytes, replay it in another process and test the repair across 115,200 combinations. Then exercise HTTP with the same tools. | `scripts/showcase lab` |

```sh
scripts/showcase
```

This runs all three [examples](examples) noninteractively with proof checking. It needs Docker with Linux amd64 and AVX2 support, Bash, curl, tar, zstd and a SHA-256 utility. Allow several GB for the pinned [community compiler and library evidence](docs/verification.md#rattle-on-linux) (882 MiB download) and container images. PostgreSQL runs on isolated loopback with synthetic data and no published ports. The script removes the containers on exit.

For a quick offline run with stable Rust, try `cargo run --offline -p pack-demo`. Replay the failure with `cargo run --offline -p pack-demo -- --replay v1/0/0/0`. Use the Rattle path above for proof checking.

## Pick a library

| Library | What it gives you | Smallest example |
| --- | --- | --- |
| [pack_http](crates/http) | Bounded HTTP/1.1 request parsing and response encoding | [Parse pipelined requests](crates/http/examples/pipeline.rs) |
| [pack_model](crates/model) | Changesets, validated IDs and text, typed queries and row decoding | [Fetch a typed ticket](crates/model/examples/typed_query.rs) |
| [pack_repo](crates/repo) | Bounded PostgreSQL queries and explicit transactions on isolated loopback | [Bind a text value](crates/repo/examples/parameter.rs) |
| [pack_check](crates/check) | Seeded property checks, shrinking, replay and first-difference diagnostics | [Reduce a failure](crates/check/examples/shrink.rs) |
| [pack_iotest](crates/iotest) | Scripted streams, exhaustive bounded fault schedules and minimization | [Retry a short transfer](crates/iotest/examples/short_io.rs) |
| [pack_frame](crates/frame) | Incremental decoding of length-prefixed frames with a payload limit | [Read across fragments](crates/frame/examples/fragments.rs) |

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
"@rattle_pack//crates/model:pack_model",
"@rattle_pack//crates/repo:pack_repo",
```

For Cargo, keep the default `rust-compat` feature enabled and use a path dependency like `pack_check = { path = "../rattle-pack/crates/check" }`. See the [Notes manifest](examples/notes/Cargo.toml) for a consumer that uses just HTTP and PostgreSQL.

## What is proved?

The [proof coverage table](docs/verification.md#functional-coverage) separates theorems from executable checks. For example, the frame decoder produces the same state and messages for any partition of the same bytes. The search proofs give local guarantees under callback contracts and attempt budgets. The HTTP proofs cover bounded stream framing with an explicit head grammar boundary. Model validation and PostgreSQL wire helpers have their own contracts. The services, SQL and rollback behavior are integration-tested.

Run `scripts/check` for the offline Rust suite. Use `scripts/showcase ci` for the Rattle examples, deliberate proof failures and the database round trip. The [Bazel gate](docs/verification.md#separate-crates) also builds separate packages and runs the property above in a fresh consumer.

## Join in

[Report a bug or propose an API](https://github.com/jrusso1020/rattle-pack/issues/new/choose), read the [contribution guide](CONTRIBUTING.md), or [report a vulnerability privately](SECURITY.md).

[MIT license](LICENSE) · [Code of conduct](CODE_OF_CONDUCT.md) · [Roadmap](docs/roadmap.md) · [Data layer design](docs/database.md)
