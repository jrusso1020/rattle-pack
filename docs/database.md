# A data layer for Rattle services

## User experience

Use the small vocabulary of [Active Record](https://guides.rubyonrails.org/active_record_basics.html) for creating and finding records. Keep storage explicit with [Ecto's changeset approach](https://hexdocs.pm/ecto/Ecto.Changeset.html). A model is a value. A changeset validates external fields and builds a typed write. Only a repository owns the connection. A handler can test validation without a server or database.

The first vertical slice is a notes application. A new note accepts only a body. The database assigns its identity. A repository inserts the validated value and returns the stored note or finds an optional note by positive ID. Missing records, validation failures and storage failures are distinct outcomes. Unknown inputs can never assign an ID. An application should pass an explicit repository to handlers and use typed operations in its domain.

## Storage contract

1. Model a persisted note as a positive signed 64-bit identity and a body of 1–256 printable ASCII bytes. Reject all-space input. Preserve spelling including punctuation and spaces. A validated body type keeps invalid values out of repository writes.
2. Use an explicit table and versioned SQL migration. Repeat critical constraints in the database. Use a separate application role with just the required table and sequence privileges. Use generated or trusted static SQL with bound parameters. Check field counts, types and lengths when decoding a row.
3. Use [PostgreSQL v3 extended queries](https://www.postgresql.org/docs/current/protocol-flow.html#PROTOCOL-FLOW-EXT-QUERY) over one local connection per operation. Require an idle ReadyForQuery and exactly the expected completion before returning data. A failed or ambiguous write must never retry automatically. A fresh connection keeps a bad session from affecting later requests.
4. Start with an isolated development network, no personal data, no secrets and no published ports. Use local trust only inside that network. The demonstration supports neither TLS nor password authentication. Production would need a supported authenticated adapter, authorization, resource budgets across clients, operational migration tooling and audit controls.

## Typed models

Import `model`, `Id`, `Text` and `Model` from [pack_db](../crates/db). The [declaration](../crates/db/model/src/declaration.rs) generates a record, its `Model::from_row` implementation, a projection and typed query columns. It uses explicit field types and source names like [Ecto.Schema](https://hexdocs.pm/ecto/Ecto.Schema.html). Like [Active Record attributes](https://api.rubyonrails.org/classes/ActiveRecord/Attributes/ClassMethods.html), a field's type also governs how it can be queried. All of this works offline.

- Declare `Book("books")` to use the public schema or `Book("catalog", "books")` for a specific schema. Column names default to field names. [Dispatch](../examples/dispatch/src/store.rs) uses `pub project: Id => "project_id"` to keep its record field independent of the database name.
- Use `Id` for positive identities, `i64` for signed integers, `bool` for booleans and `Text(128)` for nonblank printable ASCII up to 128 bytes. `Text(5, valid_status)` also calls an application predicate taking `&Text`. Rejection reports the zero-based column and `InvalidValue`.
- Wrap the type in `Option` for nullable columns. For example, `Option<Text>(128)` accepts SQL NULL and still validates every present subtitle. Equality and range filters take the underlying value. Use `query.is_null(&Book::subtitle()?)?` for missing values or `query.is_not_null(&Book::subtitle()?)?` for present ones. These predicates consume no parameter slots.
- `Book::select(limit)?` creates a query with a checked projection. `query.eq(&Book::author()?, &author_id)?` binds an Id to the mapped column. Each accessor returns a column typed for that specific model. Use `Book::table()?` when composing a lower-level query. The generated names `table`, `select`, `insert`, `update` and `COLUMNS` are reserved on the record. Use source aliases for columns with those names.
- `Book::COLUMNS` lists source names in decoder order. Match that order in hand-written SELECT and RETURNING lists. Records check exact row width and values, but same-type swaps in raw SQL can go undetected. Implement `Model` directly for custom decoding.

The [offline example](../crates/db/examples/models.rs) exercises these APIs. [Notes](../examples/notes/src/model.rs) reads the ID, body and version from a table that also has a timestamp. Its separate `NewNote` input permits only a body. Model declarations never authorize assigning an ID, generate DDL or modify recorded migrations.

## Typed writes and associations

[Notes](../examples/notes/src/model.rs) declares both directions of a relationship in one line.

```text
associations! { pub has_many Note::revisions(id) => Revision::owner(note); }
```

The arguments are required `Id` fields. The child field `note` maps to `note_id` in PostgreSQL. `Note::revisions()?` describes a `HasMany` relationship. Pass it to `db.children` or `db.children_many` with a bounded query. `Revision::owner()?` supplies the inverse `BelongsTo` for `db.parents`. No accessor opens a connection. Batched reads share a page limit across the result. The migration owns foreign keys and indexes.

```text
let create = Note::insert()?.set(Note::body()?, &body)?;
let note = db.insert(create)?;
let edit = Note::update(Note::id()?, &id)?
    .optimistic_lock(Note::version()?, expected)?
    .set(Note::body()?, &replacement)?;
let changed = db.update(edit)?;
```

Use `Database` for a single write. For a note and its revision, use `db.transaction` with `WriteSession` in scope and call `tx.insert` or `tx.update`. Propagate every error out of the callback so decoding or business validation failures roll back both records. See [the full flow](../examples/notes/src/model.rs) for error conversion.

- `set` binds the declared value type and applies the field's text length and predicate. Omit a field to use its database default on insert or leave it unchanged on update. Use `set_null` for an explicit NULL on a nullable field. Keep input allowlists in your application.
- `set_from` inserts a matching parent key with a single INSERT … SELECT. Supply a unique source key. No matching parent or a skipped `on_conflict_do_nothing` insert returns `Ok(None)`.
- Start every update with an equality, normally the primary key. `filter` adds another required equality. `optimistic_lock` compares and increments a positive version in one UPDATE. No match returns `Ok(None)`. A follow-up scoped read can distinguish a missing record from a stale edit.
- `statement()` previews PostgreSQL SQL and its separate bindings offline. Avoid logging bindings. Writes reject empty changes, duplicate assignments and more than 16 bindings including conditions. RETURNING follows the model projection. A second row aborts the PostgreSQL connection and surfaces the operation and rollback errors. Use a unique scope even with this safeguard.

## From one record to a project board

[Dispatch](../examples/dispatch) uses three related records. It depends on [pack_db](../crates/db) for database access. The [model library](../crates/db/model) owns checks for positive IDs and bounded text, row access, changesets, typed queries and schema declarations. The [wire client](../crates/db/pg_wire) owns PostgreSQL messages, row caps and session state. The [PostgreSQL module](../crates/db/src/postgres.rs) joins them. Both lower-level libraries remain usable independently.

The [application store](../examples/dispatch/src/store.rs) owns the queries. It updates the matching version and inserts a history row before committing. The [schema](../examples/dispatch/src/migrations/001_dispatch.sql) rejects duplicate versions of the same ticket and restricts the service role to specific write columns. A fresh read distinguishes stale edits from missing records. The application never automatically repeats a write. Lists use keyset pagination and enforce the same ten-row limit in SQL and at the adapter boundary.

These APIs validate parameter representations and decoded results at runtime. They do not type-check SQL against the database schema. The application owns query semantics, permission checks and placeholder order in hand-written statements.

## Schema migrations

[Active Record](https://guides.rubyonrails.org/active_record_migrations.html) records a version after the migration succeeds. [Ecto](https://hexdocs.pm/ecto_sql/Ecto.Migrator.html) exposes explicit targets and locks migration runs. [SQLx](https://docs.rs/sqlx/latest/sqlx/migrate/struct.Migrator.html) checks previously applied migrations. Rattle Pack uses these behaviors in the existing `Database` API. Applications declare a contiguous series starting at one, using static SQL or [typed schema changes](#typed-schema-changes). Each call obtains the lock, checks the complete history and commits its pending batch as one unit.

[Ecto.Migration](https://hexdocs.pm/ecto_sql/Ecto.Migration.html) puts table and index operations in explicit order. [Active Record TableDefinition](https://api.rubyonrails.org/classes/ActiveRecord/ConnectionAdapters/TableDefinition.html) groups typed columns, references and constraints with their table. Rattle Pack combines these ideas. Application record decoding stays separate from a versioned schema so later model edits cannot silently rewrite a past migration.

```rust
use pack_db::schema::{Change, Column, Kind, Table, Text};
use pack_db::{Database, Migration, Postgres, PostgresSchema};

fn main() {
    let books = Table::new("books")
        .add("id", Kind::Identity)
        .add("title", Text::new().printable(128));
    let author = Column::new("author", Text::new()).nullable();
    let changes = [
        Migration::schema(1, "books", PostgresSchema, &[Change::CreateTable(books)]).unwrap(),
        Migration::schema(2, "author", PostgresSchema, &[Change::AddColumn("books", author)]).unwrap(),
    ];
    // Run only in the disposable sandbox with a dedicated migration user.
    let db = Postgres::new(5432, "pack", "postgres").unwrap();
    let status = db.migration_status(&changes).unwrap();
    for entry in status.pending() {
        println!("Pending {} {}", entry.version, entry.name);
    }
    let report = db.migrate(&changes).unwrap();
    println!("Applied {}. Now at {}", report.applied().len(), report.current());
}
```

Run `scripts/showcase migrations` for the [complete consumer](../crates/db/examples/migrations.rs). It uses `db.migrate_to(&changes, 1)` to stop at an inclusive version, writes a book and applies the next version. It also checks a failing batch, history drift and recovery. It keeps the installed scripts intact and uses typed changes for a later version.

- `migration_status` checks history without creating the ledger. Each [report](../crates/db/model/src/migration.rs) lists installed, newly applied and remaining names and versions. A status snapshot can become stale. Every subsequent run rechecks under its own lock.
- `migrate` applies the remaining versions. Repeating a completed migration run skips DDL and leaves the recorded rows untouched. `migrate_to` refuses backward targets. Append a new version to correct an applied migration.
- The [PostgreSQL implementation](../crates/db/src/postgres/migration.rs) holds a transaction-scoped advisory lock on one dedicated connection. It reads history in pages of 64 rows. Each version, name and exact SQL body is stored in `public.pack_migrations`. Use one manifest per database. Whitespace changes count as drift. Files should contain no secrets.
- PostgreSQL parses whole bound scripts via a temporary invoker-rights function on the migration connection. Keep each script and name within the driver's 8192-byte parameter limit. Use trusted, transactional PostgreSQL SQL only. Exclude client commands, explicit transaction boundaries and nontransactional operations. Sequence increments and external effects may survive rollback.
- An install error identifies the version. A failed rollback preserves the original error. On a commit error with an unknown outcome, inspect durable state before deciding what to do. The library never retries a migration automatically.

Both demos use a separate administrative command in the sandbox. Their HTTP services start with restricted roles. This local prototype does not adopt untracked schemas, generate reverse migrations or authenticate remote connections.

### Typed schema changes

Use `Migration::schema` for new versions. The [schema declarations](../crates/db/model/src/schema.rs) describe the changes. The [PostgreSQL renderer](../crates/db/src/postgres/schema.rs) produces the SQL without opening a connection. This example creates a table and an index in one version.

```rust
pub fn books() -> Result<pack_db::Migration, pack_db::schema::SchemaError> {
    use pack_db::schema::{Change, Kind, Table, Text};
    use pack_db::{Migration, PostgresSchema};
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

1. Keep transport code independent of the model. Connect it through a driver module in `pack_db`. Implement [Database and Session](../crates/db/model/src/database.rs). Use [the PostgreSQL adapter](../crates/db/src/postgres.rs) as a reference. Keep application tables and model types in the consumer.
2. Choose numbered placeholders with `Dialect`. The SELECT renderer supports PostgreSQL `$1` and SQLite `?1` syntax. PostgreSQL is the only implemented driver. The SQLite test double checks placeholder choice. A real driver must also handle native type conversion, schema names, transactions, cancellation and errors.
3. Translate the ordered text bindings to the driver's parameters. Return text columns in projection order with SQL NULL represented by `None`. Honor the requested cap and reject excess rows. Make the adapter's standalone SELECT read-only. Application-authored SQL, including write statements, may be database specific.
4. Implement transaction reads and writes on one session. The optional [WriteSession](../crates/db/model/src/write.rs) currently receives PostgreSQL statements. Add dialect-specific write rendering before enabling it on another backend. Close or discard unfinished sessions on drop. Distinguish an unconfirmed commit from a confirmed rejection and never silently repeat an operation.
5. For typed DDL, implement `SchemaDialect` over validated changes, with stable rendering and tests for escaping. Optionally implement [MigrationSession](../crates/db/model/src/migration.rs) on the transaction. Lock before reading history and preserve the exact script identity. All writes must participate in that transaction. Drivers without this capability can still implement Database.
6. Exercise the [portable tests](../crates/db/model/src/database.rs), [association examples](../crates/db/model/examples/associations.rs) and a real two-session test like the [PostgreSQL example](../crates/db/examples/transaction.rs). Include NULL, empty fields, invalid rows, conflicting writes and rollback errors.

## Further work

Map named constraints to model fields and test cancellation and pool recovery before introducing session reuse. Keep generated IDs and relationships out of writable form fields.

For proof boundaries, distinguish local validation and message construction from PostgreSQL's execution, durability and the external peer's behavior. Test the latter with real operations. A server-side database failure returns a generic response. No SQL, request bodies or driver errors should enter application logs.
