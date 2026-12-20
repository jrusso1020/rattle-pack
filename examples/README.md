# Runnable examples

Both programs consume public library APIs. Start with one trace, then follow the links to the code you want to reuse.

| Program | Trace | Libraries |
| --- | --- | --- |
| [Notes](notes) | HTTP bytes → request → changeset → note → PostgreSQL → HTTP response | [http](../crates/http), [repo](../crates/repo) |
| [Stream lab](stream-lab) | Seed → failing write → smaller input and schedule → replay → repair → HTTP comparison | [check](../crates/check), [iotest](../crates/iotest), [frame](../crates/frame), [http](../crates/http) |

Run `scripts/showcase` from the root to exercise both programs with Rattle. See [prerequisites](../README.md#see-it-work). With a trusted extracted toolchain, set `RATTLE_TOOLS` to the directory containing `bin/rattle-run`. If Docker shares only part of your filesystem, set `RATTLE_TMP` to an existing shared directory and keep the toolchain on a shared path too.

## Where does an example belong?

- Put one public API in action in `crates/<name>/examples/`. It should work with that library alone.
- Give an application that combines libraries its own folder here, its own manifest and Bazel target, and a short guide with a command and an observable result. Keep its routes, models, migrations, fixtures and policies in that folder.
- Keep library dependencies pointed at the standard library. The [Notes manifest](notes/Cargo.toml) shows how to select two packages. To build your own service, depend directly on the packages you need and supply your own application code.

The [contract tutorial](../contracts/src/main.rt) demonstrates the smallest proof and rejection check on its own.
