# pack_pg_wire

For most applications, start with [pack_db](..). Choose this package for direct PostgreSQL protocol access.

A small PostgreSQL v3 adapter for isolated development. It connects to IPv4 loopback and uses passwordless authentication inside a private test network with disposable data. On Unix, `LocalRepo::via_mtls_proxy` uses a private socket and checks for a TLS session with a client certificate. The [trusted proxy](../../../docs/database.md#postgresql-through-a-mutual-tls-proxy) performs TLS and verifies the server.

## Queries

[Bind a value](examples/parameter.rs) with `LocalRepo::query_one("SELECT $1::text", &[value])`. Use static statements and placeholders for values. PostgreSQL infers parameter types from the statement. The adapter sends Parse, Bind, Execute and Sync in a fresh session by default.

Use `LocalRepo::with_pool(capacity, wait)` for [bounded connection reuse](../../../docs/database.md#connection-pooling). Standalone statements and transactions share one checkout limit across client clones. An exhausted checkout returns `Error::PoolTimeout`. For optional limits, pass `PoolOptions::new(capacity, wait).max_waiters(8).idle_timeout(timeout)` to `with_pool_options`. A full queue rejects new waiters with `Error::PoolQueueFull`. Inspect `pool_stats()` for current demand, refusals, timeouts and idle retirements.

- `query_one` returns zero or one row. `query_many` returns rows in wire order up to the supplied cap of 0 through 64. An additional row produces `TooManyRows` and closes the session. A cap of zero suits statements without a result set. Put a bounded `LIMIT` and a deterministic `ORDER BY` in list queries.
- The response reader accepts [parameter notifications](https://www.postgresql.org/docs/16/protocol-flow.html#PROTOCOL-ASYNC) when PostgreSQL changes or restores `DateStyle` and `TimeZone` during [schema inspection](../../../docs/database.md#inspecting-a-live-schema). Those messages count toward the frame limit. The command must still complete in the expected transaction state.
- Fields are optional byte vectors in text format. SQL NULL and an empty field are distinct. Validate column count, encoding and application invariants when constructing a model.
- SQL and each of up to 16 text parameters are limited to 8192 bytes and exclude NUL. Responses are bounded to 64 fields per row, 65536 bytes per message body, and 128 message frames per query. Timeouts apply per socket operation.

For PostgreSQL 16+ generic plans, `LocalRepo::explain` and `Transaction::explain` accept a trusted generated SELECT with placeholders. A dedicated [simple Query message](https://www.postgresql.org/docs/16/protocol-flow.html#PROTOCOL-FLOW-SIMPLE-QUERY) sends a fixed EXPLAIN prefix and the statement shape. Never interpolate request data. This low-level interface returns raw JSON which can include expressions from the schema. Use the [typed plan API](../../../docs/database.md#inspecting-a-query-plan) to retain only operations, catalog names and numeric estimates.

Use `LocalRepo::with_query_log(&log)` to [record driver operations](../../../docs/database.md#counting-and-timing-queries). The returned client and its transactions share the supplied bounded `QueryLog`. The original client is unchanged. Static statements produce one `Statement` event with the returned row count, even when the SQL changes data. Generated writes use `Insert`, `Update` or `Delete`.

## Prepared statements

`LocalRepo::with_statement_cache(capacity)` accepts 0 through 64 entries per transaction connection. The default is zero. The [cache](src/statement.rs) covers generated `select`, `write_count`, `write_returning` and `write_returning_many` calls. A hit sends Bind, Execute and Sync. Replacing a statement adds Close and Parse ahead of Bind. The response reader requires the matching acknowledgements and final transaction state. See the [application guide](../../../docs/database.md#reusing-prepared-statements) for lifetime, error recovery and a measured example.

## Transactions

Use `LocalRepo::begin` to obtain a dedicated `Transaction` with the server default or `LocalRepo::begin_at` to set [transaction isolation](../../../docs/database.md#transaction-isolation) in the opening statement. Its `query_one` and `query_many` methods accept static statements starting with SELECT, INSERT, UPDATE, DELETE or WITH, following optional ASCII whitespace. The same session processes each statement in order. To end the transaction, consume it with `commit` or `rollback`.

`Transaction::write_count` accepts trusted generated INSERT and scoped UPDATE or DELETE statements without RETURNING. It checks the [command tag](https://www.postgresql.org/docs/16/protocol-message-formats.html) and transaction status. An unexpected row, wrong command or malformed count closes the connection. Use [pack_db bulk writes](../../../docs/database.md#bulk-writes) to build these statements with bound values.

`write_returning_many` accepts trusted generated writes with RETURNING. It requires the command tag count to agree with the number of received rows and aborts the session if the caller's remaining row budget is exceeded. A budget of zero admits an all-skipped batch. `write_returning` keeps the one-row limit.

`Transaction::stream_select` opens a forward-only cursor for a trusted SELECT. The declaration, including its fixed prefix, must fit the SQL byte limit. Fetches retain one page of 1 to 64 rows at a time. The driver checks each FETCH count and requires a confirmed CLOSE on exhaustion or early exit. If a Rust caller catches a visitor panic, the transaction requires rollback. On Rattle a panic aborts the process. Use [typed streams](../../../docs/database.md#streaming-inside-a-transaction) for model validation and field projections.

Use [pack_db row locks](../../../docs/database.md#row-locks) for typed locking reads. `Transaction::set_lock_timeout` sets a positive whole number of milliseconds below the socket timeout using SET LOCAL. A rejected duration leaves an active session unchanged. SQLSTATE 55P03 maps to `Error::LockNotAvailable` for both NOWAIT and lock timeouts.

Use `LocalRepo::with_cancel_listener` for [cancellation from another thread](../../../docs/database.md#canceling-a-running-operation). The listener receives one token per checkout, including standalone statements. Forward it and return immediately. An autocommit write can succeed before PostgreSQL acts on the request. The original call preserves confirmed results. Never infer rollback from the cancellation socket closing.

Inside a transaction, use `Transaction::cancel_token` to get the handle directly. A token targets one transaction. After a cancellation attempt, roll back the whole transaction. The pool retires the connection. Use `Transaction::set_statement_timeout` for a server deadline that allows savepoint recovery.

Use [pack_db savepoints](../../../docs/database.md#savepoints) for nested work. The driver uses a fixed mark name. PostgreSQL keeps earlier marks hidden until the newest is released. Each control must confirm its tag and active transaction state. A successful rollback to a mark keeps it alive, so the driver must still release it. An open mark prevents commit.

After a synchronized ordinary statement rejection, an active savepoint permits recovery. Without a savepoint, roll back the entire transaction. A deadlock, serialization failure or abandoned callback requires full rollback. A wire error, transport failure or excess result closes the session. Dropping an open session lets PostgreSQL roll back the transaction. Commit succeeds after the server confirms both `COMMIT` and the idle state. An unconfirmed commit returns `UnknownOutcome`. Reconcile it against durable data before reissuing a write. A standalone write can also commit before the client sees a transport error. [PostgreSQL message flow](https://www.postgresql.org/docs/current/protocol-flow.html).

The [wire contracts](src/verified.rt) cover message lengths, appended Bind fields and the exact byte used to validate ReadyForQuery state. PostgreSQL controls database execution and durability. Run `cargo test -p pack_pg_wire` for transcript tests or `scripts/showcase notes` for a live round trip. The [consumer](../../../examples/notes) owns the schema, migration, SQL and validation.

## Nullable bindings and generated reads

`query_nullable` accepts `&[Option<&[u8]>]` for standalone and transaction statements. `None` emits a signed length of -1. `Some(b"")` emits zero. Read [the parameter example](examples/parameter.rs) to see both round-trip.

`LocalRepo::select` uses a fresh read-only transaction and rolls it back after the result. `Transaction::select` runs on the current connection and sees pending writes. Both accept only trusted SELECT renderings with a positive result cap. The prefix check is a guard against mistakes. Keep untrusted text in parameter bindings. Use [pack_db](..) for a typed consumer.

[SQLSTATE](https://www.postgresql.org/docs/16/errcodes-appendix.html) selects structured errors for unique, foreign key, not-null, check and exclusion constraints, serialization failures and deadlocks. Unclassified server rejections remain `Rejected`. The client discards server messages and field values. The preview now carries `Error::Constraint(Violation)`. Inspect `violation.kind` for the category. `violation.matches(schema, table, constraint)` compares all three [diagnostic names](https://www.postgresql.org/docs/16/protocol-error-fields.html) exactly. Only complete names of 1–63 bytes are retained privately. Debug formatting prints only the category. Duplicate tags for those identifiers are protocol failures. For model field errors use [pack_db](../examples/constraints.rs).
