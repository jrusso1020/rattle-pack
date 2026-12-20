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

The [application store](../examples/dispatch/src/store.rs) owns the queries. It updates the matching version and inserts a history row before committing. The [schema](../examples/dispatch/migrations/001_dispatch.sql) rejects duplicate versions of the same ticket and restricts the service role to specific write columns. A fresh read distinguishes stale edits from missing records. The application never automatically repeats a write. Lists use keyset pagination and enforce the same ten-row limit in SQL and at the adapter boundary.

These APIs validate parameter representations and decoded results at runtime. They do not type-check SQL against the database schema. The application is responsible for placeholder order, query semantics and permission checks.

## Adding a driver

1. Put the transport and its dependencies in a separate adapter package. Implement [Database and Session](../crates/model/src/database.rs). Use [pack_postgres](../adapters/postgres/src/lib.rs) as a reference. Keep application tables and model types in the consumer.
2. Choose numbered placeholders with `Dialect`. The renderer supports PostgreSQL `$1` and SQLite `?1` syntax. PostgreSQL is the only implemented driver. The SQLite test double checks placeholder choice. A real driver must also handle native type conversion, schema names, transactions, cancellation and errors.
3. Translate the ordered text bindings to the driver's parameters. Return text columns in projection order with SQL NULL represented by `None`. Honor the requested cap and reject excess rows. Make the adapter's standalone SELECT read-only. Application-authored SQL, including write statements, may be database specific.
4. Implement transaction reads and writes on one session. Close or discard unfinished sessions on drop. Distinguish an unconfirmed commit from a confirmed rejection and never silently repeat an operation.
5. Exercise the [portable tests](../crates/model/src/database.rs), [association examples](../crates/model/examples/associations.rs) and a real two-session test like the [PostgreSQL example](../adapters/postgres/examples/transaction.rs). Include NULL, empty fields, invalid rows, conflicting writes and rollback errors.

## Further work

Map named constraints to model fields, add migration tooling and test cancellation and pool recovery before introducing session reuse. Keep generated IDs and relationships out of writable form fields.

For proof boundaries, distinguish local validation and message construction from PostgreSQL's execution, durability and the external peer's behavior. Test the latter with real operations. A server-side database failure returns a generic response. No SQL, request bodies or driver errors should enter application logs.
