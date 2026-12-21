# A data layer for Rattle services

## User experience

Use the small vocabulary of [Active Record](https://guides.rubyonrails.org/active_record_basics.html) for creating and finding records. Keep storage explicit with [Ecto's changeset approach](https://hexdocs.pm/ecto/Ecto.Changeset.html). A model is a value. A changeset validates external fields and builds a typed write. Only a repository owns the connection. A handler can test validation without a server or database.

The first vertical slice is a notes application. A new note accepts only a body. The database assigns its identity. A repository inserts the validated value and returns the stored note or finds an optional note by positive ID. Missing records, validation failures and storage failures are distinct outcomes. Unknown inputs can never assign an ID. An application should pass an explicit repository to handlers and use typed operations in its domain.

## Storage contract

1. Model a persisted note as a positive signed 64-bit identity and a body of 1–256 printable ASCII bytes. Reject all-space input. Preserve spelling including punctuation and spaces. A validated body type keeps invalid values out of repository writes.
2. Use an explicit table and versioned SQL migration. Repeat critical constraints in the database. Use a separate application role with just the required table and sequence privileges. Use static SQL with bound parameters. Check field counts, types and lengths when decoding a row.
3. Use [PostgreSQL v3 extended queries](https://www.postgresql.org/docs/current/protocol-flow.html#PROTOCOL-FLOW-EXT-QUERY) over one local connection per operation. Require an idle ReadyForQuery and exactly the expected completion before returning data. A failed or ambiguous write must never retry automatically. A fresh connection keeps a bad session from affecting later requests.
4. Start with an isolated development network, no personal data, no secrets and no published ports. Use local trust only inside that network. The demonstration supports neither TLS nor password authentication. Production would need a supported authenticated adapter, authorization, resource budgets across clients, operational migration tooling and audit controls.

## From one record to a project board

[Dispatch](../examples/dispatch) uses three related records. The reusable [pack_model](../crates/model) owns checks for positive IDs and bounded text, row access, changesets and typed queries. The independent [pack_repo](../crates/repo) owns PostgreSQL messages, row caps and session state. The optional [pack_postgres](../adapters/postgres) package implements the model traits. You can also pass an adapter closure directly to `Query::fetch` or `Select::fetch`.

The [application store](../examples/dispatch/src/store.rs) owns the queries. It updates the matching version and inserts a history row before committing. The [schema](../examples/dispatch/src/migrations/001_dispatch.sql) rejects duplicate versions of the same ticket and restricts the service role to specific write columns. A fresh read distinguishes stale edits from missing records. The application never automatically repeats a write. Lists use keyset pagination and enforce the same ten-row limit in SQL and at the adapter boundary.

These APIs validate parameter representations and decoded results at runtime. They do not type-check SQL against the database schema. The application is responsible for placeholder order, query semantics and permission checks.

## Schema migrations

[Active Record](https://guides.rubyonrails.org/active_record_migrations.html) records a version after the migration succeeds. [Ecto](https://hexdocs.pm/ecto_sql/Ecto.Migrator.html) exposes explicit targets and locks migration runs. [SQLx](https://docs.rs/sqlx/latest/sqlx/migrate/struct.Migrator.html) checks previously applied migrations. Rattle Pack uses these behaviors in the existing `Database` API. Applications declare a contiguous series starting at one, using static SQL or [typed schema changes](#typed-schema-changes). Each call obtains the lock, checks the complete history and commits its pending batch as one unit.

```rust
use pack_model::{database::Database, Migration};
use pack_postgres::Postgres;

fn main() {
    // Use only inside a disposable, isolated sandbox.
    let db = Postgres::new(5432, "pack", "postgres").unwrap();
    let changes = [
        Migration::new(1, "create_books", "CREATE TABLE public.books (id integer PRIMARY KEY)"),
        Migration::new(2, "add_title", "ALTER TABLE public.books ADD COLUMN title text"),
    ];
    let status = db.migration_status(&changes).unwrap();
    for change in status.pending() {
        println!("Pending {} {}", change.version, change.name);
    }
    let report = db.migrate(&changes).unwrap();
    println!("Applied {}. Now at {}", report.applied().len(), report.current());
}
```

Run `scripts/showcase migrations` for the [complete consumer](../adapters/postgres/examples/migrations.rs). It uses `db.migrate_to(&changes, 1)` to stop at an inclusive version, writes a book and applies the next version. It also checks a failing batch, history drift and recovery. It keeps the installed scripts intact and uses typed changes for a later version.

- `migration_status` checks history without creating the ledger. Each [report](../crates/model/src/migration.rs) lists installed, newly applied and remaining names and versions. A status snapshot can become stale. Every subsequent run rechecks under its own lock.
- `migrate` applies the remaining versions. Repeating a completed migration run skips DDL and leaves the recorded rows untouched. `migrate_to` refuses backward targets. Append a new version to correct an applied migration.
- The [PostgreSQL implementation](../adapters/postgres/src/migration.rs) holds a transaction-scoped advisory lock on one dedicated connection. It reads history in pages of 64 rows. Each version, name and exact SQL body is stored in `public.pack_migrations`. Use one manifest per database. Whitespace changes count as drift. Files should contain no secrets.
- PostgreSQL parses whole bound scripts via a temporary invoker-rights function on the migration connection. Keep each script and name within the driver's 8192-byte parameter limit. Use trusted, transactional PostgreSQL SQL only. Exclude client commands, explicit transaction boundaries and nontransactional operations. Sequence increments and external effects may survive rollback.
- An install error identifies the version. A failed rollback preserves the original error. On a commit error with an unknown outcome, inspect durable state before deciding what to do. The library never retries a migration automatically.

Both demos use a separate administrative command in the sandbox. Their HTTP services start with restricted roles. This local prototype does not adopt untracked schemas, generate reverse migrations or authenticate remote connections.

### Typed schema changes

Use `Migration::schema` for new versions. The [schema declarations](../crates/model/src/schema.rs) describe the changes. The [PostgreSQL renderer](../adapters/postgres/src/schema.rs) produces the SQL without opening a connection. This example creates a table and an index in one version.

```rust
use pack_model::schema::{Change, Kind, SchemaError, Table, Text};
use pack_model::Migration;
use pack_postgres::PostgresSchema;

fn books() -> Result<Migration, SchemaError> {
    let table = Table::new("books")
        .add("id", Kind::Identity)
        .add("title", Text::new().printable(128))
        .add("state", Text::new().one_of(&["draft", "published"]).default_value("draft"));

    Migration::schema(1, "create_books", PostgresSchema, &[
        Change::CreateTable(table),
        Change::Index {
            name: "books_by_state",
            table: "books",
            columns: &["state", "id"],
            unique: false,
        },
    ])
}
```

Inspect the result with `books()?.sql()` or pass `&[books()?]` to the same database methods. Columns are required by default. Use `table.column(Column::new("author", Text::new()).nullable())` for an optional author. [Notes](../examples/notes/src/schema.rs) adds a timestamp to an existing table. [Dispatch](../examples/dispatch/src/schema.rs) uses references, a composite primary key and an ordered index.

- Steps run in declaration order. Local checks reject malformed identifiers, invalid defaults and references to a table created later in the same version. PostgreSQL checks the installed schema, reserved words and foreign key uniqueness. Choose lowercase unquoted identifiers in the `public` schema.
- Use `Change::Sql` only for trusted, complete statements such as grants. Keep their terminators. The final script, including newlines and escaped literals, must fit in 8192 bytes.
- Keep `Migration::new` for existing scripts. When converting a version, compare `migration.sql()` against the original bytes before applying. A change in whitespace counts as drift. The Notes and Dispatch showcases compare the stored scripts with their original SQL fixtures.

**Upgrading Rust callers.** `Migration` now owns its SQL. Use `migration.sql()` in place of field access. Borrow the manifest or clone an entry when reusing it. The type implements `Clone` and no longer implements `Copy`.

## Adding a driver

1. Put the transport and its dependencies in a separate adapter package. Implement [Database and Session](../crates/model/src/database.rs). Use [pack_postgres](../adapters/postgres/src/lib.rs) as a reference. Keep application tables and model types in the consumer.
2. Choose numbered placeholders with `Dialect`. The renderer supports PostgreSQL `$1` and SQLite `?1` syntax. PostgreSQL is the only implemented driver. The SQLite test double checks placeholder choice. A real driver must also handle native type conversion, schema names, transactions, cancellation and errors.
3. Translate the ordered text bindings to the driver's parameters. Return text columns in projection order with SQL NULL represented by `None`. Honor the requested cap and reject excess rows. Make the adapter's standalone SELECT read-only. Application-authored SQL, including write statements, may be database specific.
4. Implement transaction reads and writes on one session. Close or discard unfinished sessions on drop. Distinguish an unconfirmed commit from a confirmed rejection and never silently repeat an operation.
5. Optionally implement [MigrationSession](../crates/model/src/migration.rs) on the transaction. Lock before reading history and preserve the exact script identity. All writes must participate in that transaction. Drivers without this capability can still implement Database.
6. Exercise the [portable tests](../crates/model/src/database.rs), [association examples](../crates/model/examples/associations.rs) and a real two-session test like the [PostgreSQL example](../adapters/postgres/examples/transaction.rs). Include NULL, empty fields, invalid rows, conflicting writes and rollback errors.

## Further work

Map named constraints to model fields and test cancellation and pool recovery before introducing session reuse. Keep generated IDs and relationships out of writable form fields.

For proof boundaries, distinguish local validation and message construction from PostgreSQL's execution, durability and the external peer's behavior. Test the latter with real operations. A server-side database failure returns a generic response. No SQL, request bodies or driver errors should enter application logs.
