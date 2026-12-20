# Reproducing the checks

The code targets [anthropics/rattle at 3237c1496](https://github.com/anthropics/rattle/tree/3237c1496bb7566637d2bacf51c67d8c984d4e56).

## Functional coverage

Each package calls functions with AnTT postconditions in its own Rattle module. These statements quantify over inputs satisfying the functions' preconditions. The `#[total]` functions also prove termination without panic under those conditions assuming no thread is starved. Operations that may grow a vector specify their result on normal return.

| Package and source | Functional contract | Behavior checked by examples and tests |
| --- | --- | --- |
| [pack_check](../crates/check/src/verified.rt) | The longest equal prefix fits both inputs, agrees byte for byte and ends at a mismatch or an input boundary. For a positive bound, the draw is the exact remainder. A valid chunk advances within the input. The midpoint stays in the active half-open interval. | Assembly of the report, corpus order, signed range conversion, text generation, replay, predicate calls and budgets |
| [pack_iotest](../crates/iotest/src/verified.rt) | A read copies exactly the smallest permitted count, leaves the target tail intact and consumes only that prefix. A write appends the exact accepted prefix. Removing a valid schedule index returns its old ID and concatenates the exact two remaining slices. | Enumerating the entire bounded space, seeking a smaller failure, advancing scripts and recovering after errors |
| [pack_frame](../crates/frame/src/verified.rt) | The encoder accepts exactly in-limit lengths and returns the four-byte big-endian length followed by the original bytes. A header step updates the base-256 prefix, checks the completed length and resets the header. With positive remaining length, a payload step consumes one byte and emits exactly at completion, preserving previous outputs. | The public loop's dispatch across arbitrary chunks, empty-frame handling, sticky rejection, EOF classification and complete round trips |

The [comparison invariant](../crates/check/proofs/Invariants.antt) records equality up to the current offset and decreases the distance to the comparison limit. The frame [specification](../crates/frame/specs/Lib.antt) defines a prefix step modulo 2³² and imports the standard big-endian representation. No package adds axioms. The separate [accounting example](../contracts/src/main.rt) remains a small tutorial.

A verdict for a Rust-dialect wrapper does not establish all of its functional behavior. Runtime assertions can still panic. The 115,200 repaired cases are a finite regression test. No general theorem here establishes that an arbitrary property is true, a failure is globally minimal, every possible stream round-trips, or a network delivers data.

## Rattle on Linux

Use x86-64 Linux with AVX2. A quick path is the unofficial [rattleup release](https://github.com/mikamika06/rattleup/releases/tag/rattle-3237c1496). If you choose to trust this distribution, run the following in a fresh checkout with Bash, curl, tar and zstd.

```sh
(
set -eu
tools=$(mktemp -d)
curl -fsSL --retry 3 https://github.com/mikamika06/rattleup/releases/download/rattle-3237c1496/rattle-x86_64-linux.tar.zst -o "$tools/tools.zst"
echo "71fce15c5c67b74e81a5236d9e5d1a3018adb6ad7244cd82bafa6cd810b3d78f  $tools/tools.zst" | sha256sum -c -
tar --zstd -xf "$tools/tools.zst" -C "$tools"
export PATH="$tools/rattle-x86_64-linux/bin:$PATH"
scripts/rattle
)
```

The hash pins the release file. The publisher supplies the compiler and the precomputed library evidence. The [workflow](../.github/workflows/check.yml) runs the four demos and negative controls in a network-disabled container. The separate Bazel job runs on a disposable GitHub-hosted Linux VM with network access for dependency resolution. It uses read-only repository permissions and disables credential persistence. Only trusted revisions should run these jobs. Use only trusted code in an isolated environment. Never share writable proof caches with other users. Read the upstream [threat model](https://github.com/anthropics/rattle/blob/main/rattle/docs/THREAT_MODEL.md).

`scripts/rattle examples` runs the individual examples. `scripts/rattle demo` runs the combined one. Each builds a fresh single-crate program in a temporary directory, copying the relevant library sources as sibling modules. The staging script qualifies the checker's invariant names for that module layout and uses the checker's default tactic when all packages are linked. Bazel uses each original crate's proof files directly. `rattle-run --proved` is required. The script never falls back to unproved compilation.

## Negative proof test

```sh
scripts/rattle contract
```

Each control starts from a clean, proved program. The script edits one line at a time in a scratch copy and requires the compiler to identify the corresponding failed obligation.

| Changed code | Required failure |
| --- | --- |
| Stop comparison at offset zero | Maximality of the common prefix |
| Skip the read copy | Exact destination contents |
| Append a payload byte twice | Partial payload contents |
| Write a little-endian length | Exact encoded wire bytes |
| Ignore the accepted count | Remaining-byte accounting |

For your own trusted program, supply a crate directory with `src/main.rt`, an alternative main file and the exact goal identifier printed in the compiler's suggested import.

```sh
scripts/expect-rejection ./program ./bad-main.rt my_function-returns-goal
```

The original must prove first. The changed copy must then fail with a single unresolved tactic error naming that goal. The command checks diagnostics for this compiler revision and fails closed on other formats. Both builds use fresh caches. Neither program is executed. The command copies only src, specs, lemmas and proofs. Limit use to trusted, self-contained crates compatible with rattle-run. To demonstrate that the implementation is constrained, keep its contract unchanged and edit only the function body.

## Separate crates

For development with [Bazel 9.3.1 and upstream's build instructions](https://github.com/anthropics/rattle/blob/main/rattle/README.md), use the complete upstream tree including `antt` and `x86-model`. Set `RATTLE` to the absolute path of its inner `rattle` folder containing `MODULE.bazel`. With a compiler built from source, run from Rattle Pack's root.

```sh
bazel test --override_module=rattle="$RATTLE" --test_output=errors //crates/...
bazel run --override_module=rattle="$RATTLE" //demo:demo
bazel run --override_module=rattle="$RATTLE" //contracts:accounting
```

For the prebuilt route, use a disposable upstream checkout at the stated revision. Run `rattle-bazel-setup "$RATTLE"` there, then include `--define checked=take` on each Bazel command to use the bundled library checks. This requires trusting the distribution. A library build alone does not validate all obligations in a linked client.

## Fast local loop

With Python 3, stable Rust, rustfmt and Clippy installed, run `scripts/check`. Rattle loads `verified.rt` directly. The default Cargo feature `rust-compat` selects a checked-in Rust view of that file. Keep this feature enabled for Cargo. After changing any contracted function run `scripts/project` to regenerate the views. The script removes supported contract lines, the proof import and Rattle attributes, then formats the remaining implementation. CI compares each result byte for byte. The Rust binaries themselves carry no Rattle verdict. This path needs no network, third-party Rust dependencies, Rattle installation or Linux VM. Use `cargo test -p pack_frame` to narrow the run to one package.

For a single command that tests the crates, runs the integrated demo and contract program, and runs the README snippet in a fresh consumer module, use `RATTLE=/absolute/path/to/rattle/rattle scripts/bazel-check`. Set `CHECKED=take` only when using the recorded library evidence. This gate needs network access for Bazel dependencies.
