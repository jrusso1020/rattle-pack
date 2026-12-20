# A data layer for Rattle services

## User experience

Use the small vocabulary of [Active Record](https://guides.rubyonrails.org/active_record_basics.html) for creating and finding records. Keep storage explicit with [Ecto's changeset approach](https://hexdocs.pm/ecto/Ecto.Changeset.html). A model is a value. A changeset validates external fields and builds a typed write. Only a repository owns the connection. A handler can test validation without a server or database.

The first vertical slice is a notes application. A new note accepts only a body. The database assigns its identity. A repository inserts the validated value and returns the stored note or finds an optional note by positive ID. Missing records, validation failures and storage failures are distinct outcomes. Unknown inputs can never assign an ID. An application should pass an explicit repository to handlers and use typed operations in its domain.

## Storage contract

1. Model a persisted note as a positive signed 64-bit identity and a body of 1–256 printable ASCII bytes. Reject all-space input. Preserve spelling including punctuation and spaces. A validated body type keeps invalid values out of repository writes.
2. Use an explicit table and versioned SQL migration. Repeat critical constraints in the database. Use a separate application role with just the required table and sequence privileges. Use static SQL with bound parameters. Check field counts, types and lengths when decoding a row.
3. Use [PostgreSQL v3 extended queries](https://www.postgresql.org/docs/current/protocol-flow.html#PROTOCOL-FLOW-EXT-QUERY) over one local connection per operation. Require an idle ReadyForQuery and exactly the expected completion before returning data. A failed or ambiguous write must never retry automatically. A fresh connection keeps a bad session from affecting later requests.
4. Start with an isolated development network, no personal data, no secrets and no published ports. Use local trust only inside that network. The demonstration supports neither TLS nor password authentication. Production would need a supported authenticated adapter, authorization, resource budgets across clients, operational migration tooling and audit controls.

## Evolution

- Extract a shared repository interface after a second model demonstrates which operations repeat. Keep generated IDs, timestamps and associations out of mutable input fields. Map stable constraint names to field-level changeset errors.
- Add a typed query layer with a closed set of identifiers, parameter binding and bounded pagination. Test nullability, numeric limits and text encoding against the real adapter.
- Add transactions with explicit commit and rollback states. Test cancellation, ambiguous commits, concurrent updates with optimistic locking and pool recovery before adding reuse. Migrations need an application compatibility window and a rollback rehearsal on disposable copies.
- Add explicit preloading and bounded associations. Consider code generation for the schema only after the first two models agree on a pattern. Avoid global state, hidden reads and automatic mass assignment.

For proof boundaries, distinguish local validation and message construction from PostgreSQL's execution, durability and the external peer's behavior. Test the latter with real operations. A server-side database failure returns a generic response. No SQL, request bodies or driver errors should enter application logs.
