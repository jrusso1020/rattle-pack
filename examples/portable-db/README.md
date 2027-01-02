# One typed consumer, three real engines

Run `python3 examples/portable-db/check.py` from a checkout with Cargo, Python,
Docker and SQLite 3.35+ installed. The script uses the repository's pinned official
PostgreSQL test image (pull it first with `docker pull "$(scripts/postgres-image)"`
if absent). It binds an ephemeral IPv4 loopback port with trust authentication for
synthetic data only. It removes its container/volume and temporary consumer/files.

The script copies the application sources into a fresh Cargo package depending on public
pack_db and the experimental SQLite/MySQL crates by local path. It checks source
identity, runs strict Clippy, builds once, and runs the same typed
create/read/update/delete and transaction-rollback helpers against all three real engines.
Only concrete setup and reviewed migration SQL differ. A second process reopens
each backend and verifies the committed row persisted and rolled-back row did not.
Invalid backend, PostgreSQL port and SQLite path choices fail visibly.

This is experimental merged source and acceptance work through main `6ad0e2bb`,
not a new published release or production-complete parity. A prior v0.6.0 release
already exists. See the
[current scope matrix](PARITY.md#current-merged-scope). Cargo engine evidence,
native compilation and conditional theorem/verdict/runtime acceptance are distinct.
Native gates retain exact source, cache, premise and runtime receipts and their
existing resource limits. The historical milestone notes record evidence available
at the time; they do not override the current merged scope.

The common bounded helpers now cover scalar/default values, associations, supported
joins/preloads, nested writes and owned optimistic updates. Explicit typed Binary
and savepoint capabilities use their documented opt-in targets. Default native
MySQL remains `//experiments/mysql/native:pack_mysql_native`; savepoints instead
select `//experiments/mysql/native/savepoints:pack_mysql_native` with its exact
additional contract. Never link both variants in one consumer. Legacy generic
Binary remains rejected. Pools, general isolation/locking and migrations retain
engine-specific boundaries; MySQL DDL is not transactionally atomic.

The same fresh consumer now also checks bound ticket scope and deterministic
two-page `page_by((priority,id), ...)` reads on real PostgreSQL, SQLite and MySQL.
Configure official Connector/C files as in experiments/mysql/README.md. See
[the prioritized parity plan](PARITY.md). This is Cargo public-import runtime
evidence; a native linked diagnostic alone does not replace the required native
package/theorem acceptance.

MySQL fixture bootstrap is the static `mysql-bootstrap.sql`, executed by the
harness through the mysql CLI text protocol before the public Cargo consumer.
MySQL 8.4's prepared-statement whitelist supports CREATE TABLE but excludes CREATE
TRIGGER ([official source](https://github.com/mysql/mysql-server/blob/8.4/sql/sql_prepare.cc)).
Application queries/writes still use bound prepared statements; there is no driver
fallback or guard relaxation. Setup failures are fatal and phase-labelled. This routing is included in merged acceptance; stub tests alone establish
only dispatch/error handling, not engine behavior.
