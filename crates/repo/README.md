# pack_repo

A small PostgreSQL v3 adapter for isolated development. It connects only to IPv4 loopback and requires a server that accepts the session without a password. There is no TLS or password exchange. Use disposable data and keep trust authentication isolated.

[Bind a value](examples/parameter.rs) with `LocalRepo::query_one("SELECT $1::text", &[value])`. The statement is a static string. PostgreSQL must be able to infer parameter types. Use placeholders for values and keep table and column names fixed. The adapter sends Parse, Bind, Execute and Sync in a fresh session for each call.

- A successful call returns zero or one row. Fields are optional byte vectors in text format. SQL NULL and an empty field are distinct. Validate column count, encoding and application invariants when constructing a model.
- SQL and each of up to 16 text parameters are limited to 8192 bytes and exclude NUL. Responses are bounded to 64 fields per row and 65536 bytes per message body. More than one row is an error.
- Timeouts apply per socket operation. A failure after sending a write can follow a commit. Never assume that an error implies rollback. The adapter does no automatic retry.

The [wire contracts](src/verified.rt) check message length decoding and the length and contents of an appended Bind field. Run `cargo test -p pack_repo` offline or `scripts/showcase notes` for a real database round trip. The [consumer](../../examples/notes) owns the schema, migration, SQL and validation. See the [data layer plan](../../docs/database.md) for future modeling, transactions and pooling.
