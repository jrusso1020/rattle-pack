# Reproducing the checks

The code targets [anthropics/rattle at 3237c1496](https://github.com/anthropics/rattle/tree/3237c1496bb7566637d2bacf51c67d8c984d4e56). Rattle Pack uses three kinds of evidence.

| Check | What a pass establishes |
| --- | --- |
| Rust compatibility | The Rust dialect sources build and the listed tests and examples pass on rustc. |
| Rattle executables | The compiler accepted the selected program under its standard safety guarantees. The examples ran and checked concrete outputs. Ordinary assertions in the dialect can still panic. |
| Remaining-byte contract | Given `n ≤ pending`, `remaining` returns a value that sums with `n` to `pending`. The program also specifies its return status. A deliberately broken variant must fail this function's postcondition. |

None of the libraries depend on the separate arithmetic example. The checker's finding of a smaller case depends on the predicate and budget. We do not claim a globally minimal failure, proof over every generated input, or correctness of the operating system.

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

The hash pins the release file. The publisher supplies the compiler and the precomputed library evidence. The [workflow](../.github/workflows/check.yml) runs the four demos and negative control in a network-disabled container. The separate Bazel job runs on a disposable GitHub-hosted Linux VM with network access for dependency resolution. It uses read-only repository permissions and disables credential persistence. Only trusted revisions should run these jobs. Use only trusted code in an isolated environment. Never share writable proof caches with other users. Read the upstream [threat model](https://github.com/anthropics/rattle/blob/main/rattle/docs/THREAT_MODEL.md).

`scripts/rattle examples` runs the individual examples. `scripts/rattle demo` runs the combined one. Each builds a fresh single-crate program in a temporary directory, copying the relevant library sources as sibling modules. `rattle-run --proved` is required. The script never falls back to unproved compilation.

## Negative proof test

```sh
scripts/rattle contract
```

The runner changes `pending - n` to `pending` in a scratch copy. The expected result is `REJECTED  remaining-returns-goal`.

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

With stable Rust, rustfmt and Clippy installed, run `scripts/check`. This path needs no network, third-party Rust dependencies, Rattle installation or Linux VM. Use `cargo test -p pack_frame` to narrow the run to one package.

For a single command that tests the crates, runs the integrated demo and contract program, and runs the README snippet in a fresh consumer module, use `RATTLE=/absolute/path/to/rattle/rattle scripts/bazel-check`. Set `CHECKED=take` only when using the recorded library evidence. This gate needs network access for Bazel dependencies.
