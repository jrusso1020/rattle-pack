# Contributing to Rattle Pack

A small regression test, a clearer proof explanation or a runnable example is a good first contribution. Pick one [library](README.md#pick-a-library). Start a [design issue](https://github.com/jrusso1020/rattle-pack/issues/new/choose) before changing a public API or adding a dependency so we can discuss the use case. See the [roadmap](docs/roadmap.md) for open questions.

## Run one package

Fork the repository, clone your fork and work on a branch. From the root, with stable Rust and Cargo installed, try

```sh
cargo test --offline -p pack_http
cargo run --offline -p pack_http --example pipeline
```

The example splits an HTTP body across reads and immediately parses the following request. Try adding a test that cuts the stream at a different byte.

## Where changes go

- Keep leaf crates independently usable with only the standard library. The [database package](crates/db) composes its two local libraries. Applications should only need `pack_db` for database work. Put a minimal consumer in its `examples/` directory. Put multi-library applications and their domain rules under [examples/](examples).
- Edit the original `.rt` module, then run `scripts/project http` (replace `http` with your package name). Commit the generated Rust compatibility files with the source. Edit ordinary, handwritten `.rs` files directly.
- Keep specifications in `specs/` and proof steps in `proofs/`. Explain contract changes, add a failing case or negative control, and update the [coverage table](docs/verification.md#functional-coverage). Distinguish what the prover checks from what a test exercises.
- Use synthetic data. Include the smallest failing input, replay seed and revision when possible. Follow the [security policy](SECURITY.md) for sensitive reports.

## Before opening a pull request

Run `scripts/check` from the root with Bash, Python 3, stable Rust, rustfmt and Clippy. It checks generated files, formatting, package dependencies, tests, examples and replay offline. Run `scripts/showcase ci` for linked proofs and live examples if you have the [Docker prerequisites](README.md#see-it-work). The separate [Bazel build](docs/verification.md#separate-crates) exercises external consumers. Pull requests to main run all three gates across parallel jobs. See the [hosted measurements](docs/plans/2026-12-22-ci.md#hosted-results) and [cache policy](docs/verification.md#hosted-bazel-cache) when investigating slow runs.

Describe the behavior and why it matters, list the checks you ran and name any you skipped. Include a reproduction or example for public changes. Keep unrelated refactors separate. Only contribute material you can distribute under the [MIT license](LICENSE). Follow the [code of conduct](CODE_OF_CONDUCT.md).
