# Rattle Pack

Find a byte-stream bug, shrink the input, and replay it without opening a socket.

Three independent libraries for [Rattle](https://github.com/anthropics/rattle), written in its Rust dialect. They also run on stable Rust. Each uses only the standard library.

| Library | What it gives you | Example |
| --- | --- | --- |
| [pack_check](crates/check) | Seeded byte cases, direct replay and budgeted shrinking | [Reduce a failure to two bytes](crates/check/examples/shrink.rs) |
| [pack_iotest](crates/iotest) | Scripted readers and writers for partial transfers, interruptions, EOF and errors | [Retry a short transfer](crates/iotest/examples/short_io.rs) |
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
FOUND   seed 42 case 1 reduced 256 bytes to [0, 0]
REPLAY  wrote 5 of 6 bytes. Decoder reports TruncatedPayload.
FIXED   write_all preserved both frames in 512 cases.
LIMIT   rejected a 257-byte claim at the header. Limit is 256.
```

The demo uses the actual captured bytes to reproduce the failure. The repair retries interrupted writes, reads the stream in fragments, and checks that an empty message after the first one survives too. It exits with an error if the bug disappears from the broken example or the repair fails a case.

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

For Cargo, use a path dependency like `pack_check = { path = "../rattle-pack/crates/check" }`. See the [demo manifest](demo/Cargo.toml) for all three.

## Test the contract too

[The Rattle example](contracts/src/main.rt) specifies that bytes still pending plus bytes already accepted equal the original total. Run `scripts/rattle contract` to check the baseline and then make the verifier reject an implementation that ignores partial progress. The [negative test command](scripts/expect-rejection) is reusable with your own program.

| Command | Checks |
| --- | --- |
| `scripts/rattle` | Four proof-enabled Rattle demos and the negative contract test |
| `scripts/check` | Formatting, Clippy, Rust tests, diagnostic checks and demos |
| [Bazel tests](docs/verification.md#separate-crates) | Rattle's test harness for each package |

## Scope

Experimental and independent of Anthropic and Open Rattle. The examples exercise deterministic in-memory I/O. The separate arithmetic contract covers the remaining byte count. The libraries have no general proof of codec correctness, transport delivery or minimality of a counterexample. See [verification and trust assumptions](docs/verification.md) before using results. Rattle is a research preview. Keep it away from production and untrusted programs.

[MIT license](LICENSE) · [Roadmap](docs/roadmap.md)
