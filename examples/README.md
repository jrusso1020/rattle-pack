# Runnable examples

All three programs consume public library APIs. Start with one trace, then follow the links to the code you want to reuse.

| Program | Trace | Libraries |
| --- | --- | --- |
| [Dispatch](dispatch) | Terminal → HTTP → changeset → versioned ticket and history → framed export | [http](../crates/http), [db](../crates/db), [frame](../crates/frame), plus check and iotest in tests |
| [Notes](notes) | HTTP bytes → request → changeset → note → PostgreSQL → HTTP response | [http](../crates/http), [db](../crates/db) |
| [Stream lab](stream-lab) | Seed → failing write → smaller input and schedule → replay → repair → HTTP comparison | [check](../crates/check), [iotest](../crates/iotest), [frame](../crates/frame), [http](../crates/http) |

Run `scripts/showcase` from the root to exercise all three with Rattle. Use `scripts/showcase console` to explore Dispatch interactively. See [prerequisites](../README.md#see-it-work). With a trusted extracted toolchain, set `RATTLE_TOOLS` to the directory containing `bin/rattle-run`. If Docker shares only part of your filesystem, set `RATTLE_TMP` to an existing shared directory and keep the toolchain on a shared path too.

## Try just one library

Each row points to a complete consumer with one library dependency. The first seven commands use stable Rust offline. The last one builds the parameter example with Rattle and runs it against the disposable database as part of the full check.

| Source | Command | Expected result |
| --- | --- | --- |
| [shrink.rs](../crates/check/examples/shrink.rs) | `cargo run --offline --example shrink` | A counterexample shrinks to `[3, 0]` |
| [short_io.rs](../crates/iotest/examples/short_io.rs) | `cargo run --offline --example short_io` | Interrupted reads and writes complete successfully |
| [fragments.rs](../crates/frame/examples/fragments.rs) | `cargo run --offline --example fragments` | One message arrives in three fragments |
| [pipeline.rs](../crates/http/examples/pipeline.rs) | `cargo run --offline --example pipeline` | A split body ends exactly where the next request begins |
| [models.rs](../crates/db/examples/models.rs) | `cargo run --offline --example models` | A typed book query filtered by the mapped author ID |
| [typed_query.rs](../crates/db/model/examples/typed_query.rs) | `cargo run --offline --example typed_query` | Typed bindings and a decoded ticket with an in-memory adapter |
| [associations.rs](../crates/db/model/examples/associations.rs) | `cargo run --offline --example associations` | Two filtered tickets and one shared project |
| [parameter.rs](../crates/db/pg_wire/examples/parameter.rs) | `scripts/showcase ci` | PostgreSQL echoes a bound value without using a table |

Run `scripts/showcase migrations` for [schema installation, upgrade and recovery](../crates/db/examples/migrations.rs) through the public database API.

Run `scripts/showcase nested` to [save a playlist and its tracks](../crates/db/examples/nested.rs). Follow decoded inputs through validation, a mixed insert and update, [explicit unlinking and deletion](../docs/database.md#removing-children-explicitly) and rollback when another writer moves a track.

For a real database, [transaction.rs](../crates/db/examples/transaction.rs) demonstrates typed reads, isolation across two PostgreSQL sessions and [named transaction steps](../docs/database.md#named-transaction-steps). Run `scripts/showcase notes`.

## Where does an example belong?

- Put one public API in action in `crates/<name>/examples/`. It should work with that library alone.
- Give an application that combines libraries its own folder here, its own manifest and Bazel target, and a short guide with a command and an observable result. Keep its routes, models, migrations, fixtures and policies in that folder.
- Use the public package entry point. Keep dependencies between libraries inside the package. The [Notes manifest](notes/Cargo.toml) shows how to select packages. To build your own service, depend directly on the packages you need and supply your own application code.

The [contract tutorial](../contracts/src/main.rt) demonstrates the smallest proof and rejection check on its own.
