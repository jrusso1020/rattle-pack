# pack_postgres

Use typed model queries and transaction callbacks with PostgreSQL 16 in a disposable loopback environment. This optional package connects [pack_model](../../crates/model) to [pack_repo](../../crates/repo). The two core libraries continue to work independently. Neither imports this package.

## Start with a transaction

Run `scripts/showcase notes` from the repository root with the [showcase prerequisites](../../README.md#see-it-work). Read the [standalone example](examples/transaction.rs) alongside the output. It uses the Notes table created by the harness.

1. Insert a note with a bound value and decode the returned ID.
2. Run a typed SELECT through the same session. The transaction sees the new note. A second connection cannot see it.
3. Return an application error and check the note is absent after rollback.
4. Submit an empty body and check PostgreSQL reports a typed check constraint error. The service's two test records remain intact.

## Manage a schema

Call `db.migration_status(&changes)`, `db.migrate_to(&changes, version)` or `db.migrate(&changes)` with a slice of `pack_model::Migration`. See the [guide](../../docs/database.md#schema-migrations) or run the [standalone example](examples/migrations.rs) with `scripts/showcase migrations`. Use a dedicated migration role separate from application traffic.

## Use the adapter

For a Cargo consumer in a sibling directory, add the following to your manifest. For Rattle, depend on `@rattle_pack//adapters/postgres:pack_postgres`, `@rattle_pack//crates/model:pack_model` and the standard library.

```toml
[dependencies]
pack_model = { path = "../rattle-pack/crates/model" }
pack_postgres = { path = "../rattle-pack/adapters/postgres" }
```

Import `pack_model::database::{Database, Session}` and `pack_postgres::Postgres`. Construct a client with `Postgres::new(5432, "pack", "pack_app")`. Use the [Dispatch store](../../examples/dispatch/src/store.rs) for a complete consumer.

| Operation | Semantics |
| --- | --- |
| `db.all(select)` | A bounded page on a new read-only connection |
| `db.optional(select)` | Zero or one result, overriding the query limit to detect a second match |
| `db.children`, `db.children_many`, `db.parents` | Explicit association reads with key validation, one shared page per query |
| `db.transaction(op)` | Commit on success and roll back on callback error |
| `tx.fetch(query)`, `tx.all(select)` | Static typed statements and generated reads on the same session |

The [transaction error](../../crates/model/src/database.rs) separates begin, operation, rollback and commit failures. A failed rollback preserves the operation error. Treat an unknown commit outcome as requiring reconciliation. The adapter never retries.

Use only trusted generated SQL and static statements. No passwords, TLS, remote connections or pooling are supported. The [driver contract](../../docs/database.md#adding-a-driver) explains portability and the limits of the text representation.
