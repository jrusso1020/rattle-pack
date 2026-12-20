# Rattle Pack

Find a byte-stream bug, shrink the input, and replay it without opening a socket.

Three independent libraries for [Rattle](https://github.com/anthropics/rattle), with functional contracts on the operations that compare, transfer, and frame bytes. They also run on stable Rust. Each uses only the standard library.

| Library | What it gives you | Example |
| --- | --- | --- |
| [pack_check](crates/check) | First-difference diagnostics, byte, integer and printable text generators, replay and shrinking | [Reduce a failure to two bytes](crates/check/examples/shrink.rs) |
| [pack_iotest](crates/iotest) | Scripted streams, exhaustive bounded fault schedules and schedule minimization | [Retry a short transfer](crates/iotest/examples/short_io.rs) |
| [pack_frame](crates/frame) | An incremental decoder for four-byte big-endian length prefixes with a payload limit | [Read across three fragments](crates/frame/examples/fragments.rs) |

## Run the demo

A successful `write` can leave bytes unsent. Our [demo](demo/src/main.rs) gives the writer five bytes of space. A four-byte header fits. What happens when the payload needs two bytes?

```sh
git clone https://github.com/jrusso1020/rattle-pack.git
cd rattle-pack
scripts/rattle demo
```

Use [rattle-run on x86-64 Linux](docs/verification.md), or run the same demo on a Mac with `cargo run --offline -p pack-demo`.

```text
FOUND   seed 42 case 1 reduced 256 bytes to [0, 0] and [1, 1, 0] to [0]
WITNESS v1/0/0/0
REPLAY  wrote 5 of 6 bytes. Missing byte at offset 5. TruncatedPayload.
FIXED   write_all preserved both frames in 512 cases x 225 schedule pairs.
LIMIT   rejected a 257-byte claim at the header. Limit is 256.
```

The two interruptions turn out to be irrelevant. One short write loses the last byte of a two-byte payload. Replay that case in a fresh process with the printed witness.

```sh
cargo run --offline -p pack-demo -- --replay v1/0/0/0
```

The demo's `v1` format stores write IDs followed by decimal payload bytes. ID `0` accepts up to five bytes and ID `1` interrupts. Exit status 0 confirms the bug and the repair, 1 means the witness no longer fails, and 2 means invalid input. Witnesses contain the actual payload. Use synthetic data before sharing one.

The repair uses `write_all`. For each of 512 payload cases, the demo checks all 15 write schedules against all 15 read schedules through length three. Each side can interrupt or limit a transfer. The test checks that both the original message and a following empty message arrive intact.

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
```

For Cargo, keep the default `rust-compat` feature enabled and use a path dependency like `pack_check = { path = "../rattle-pack/crates/check" }`. See the [demo manifest](demo/Cargo.toml) for all three.

## Check the contracts

The libraries call the functions specified in their own `verified.rt` files. The [proof coverage table](docs/verification.md#functional-coverage) links the contracts, explains the preconditions and lists what still depends on tests.

| Command | Checks |
| --- | --- |
| `scripts/rattle` | Four proof-enabled Rattle programs, replay and five negative controls |
| `scripts/rattle contract` | Reject early comparison, missing copy, duplicate byte, swapped endianness and incorrect accounting |
| `scripts/check` | Generated Rust source, formatting, Clippy, unit tests, examples and replay |
| [Bazel tests](docs/verification.md#separate-crates) | Each package's native tests and a consumer built from the example above |

## Scope

Experimental and independent of Anthropic and Open Rattle. The proofs cover specific operations. The public decoder loop, arbitrary predicates and operating-system delivery have no end-to-end correctness theorem here. Read the [verification and trust assumptions](docs/verification.md) before using results. Rattle is a research preview. Keep it away from production and untrusted programs.

[MIT license](LICENSE) · [Roadmap](docs/roadmap.md)
