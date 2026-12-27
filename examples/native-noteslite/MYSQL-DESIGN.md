# MySQL design boundary (no implementation)

Primary references, fetched successfully from the MySQL 8.4 reference manual:

- https://dev.mysql.com/doc/refman/8.4/en/atomic-ddl.html
- https://dev.mysql.com/doc/refman/8.4/en/implicit-commit.html

Atomic DDL combines supported dictionary, storage-engine and binary-log changes
into an atomic operation, including crash recovery. It does not make DDL part of
a caller's multi-statement transaction. DDL generally implicitly commits an active
transaction before execution and, for most listed statements, after execution.
Temporary-table exceptions also do not give ordinary rollback semantics.

Therefore a future adapter must not claim the same transactional migration-batch
rollback guarantee merely because MySQL8.4 offers atomic DDL. Before implementing,
separate single-DDL atomicity, data-transaction atomicity and migration-ledger
recovery. Define explicit partial-install detection/reconciliation for a failed
multi-DDL batch, or reject unsupported migrations before execution. Preserve
shared typed service operations where real engine behavior matches; expose
migration limitations rather than silently inheriting PostgreSQL/SQLite semantics.
No driver, SQL translation, schema changes or MySQL runtime evidence is included.
