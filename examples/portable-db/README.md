# One typed consumer, two real engines

Run `python3 examples/portable-db/check.py` from a checkout with Cargo, Python,
Docker and SQLite 3.35+ installed. The script uses the repository's pinned official
PostgreSQL test image (pull it first with `docker pull "$(scripts/postgres-image)"`
if absent). It binds an ephemeral IPv4 loopback port with trust authentication for
synthetic data only. It removes its container/volume and temporary consumer/files.

The script copies one source file into a fresh Cargo package depending on public
pack_db and the experimental pack_sqlite crate by local path. It checks source
identity, runs strict Clippy, builds once, and runs the same generic model, typed
create/read/update/delete and transaction-rollback code against both real engines.
Only concrete setup and reviewed migration SQL differ. A second process reopens
each backend and verifies the committed row persisted and rolled-back row did not.
Invalid backend, PostgreSQL port and SQLite path choices fail visibly.

This is a Rust compatibility consumer, not a native proof claim. Native SQLite
requires its separate documented conditional foreign-boundary gate. No runtime
erasure, adapter registration or shared setup facade is introduced. The fixture
uses explicit IDs and a boolean; it does not establish portable generated defaults,
lock/isolation behavior, error classifications, pools, PostgreSQL row locks,
ILIKE, arrays or unsupported schema/SQL
features. Those capabilities remain backend-specific. PostgreSQL connection errors
are labeled at connect/migrate, because constructor validation alone does not open
a connection. SQLite setup rejects memory/URI paths as documented by its adapter.

The model and operation functions are identical for both engines; future application
integration can reuse this typed seam without changing existing native Notes code.

The same fresh consumer now also checks bound ticket scope and deterministic
two-page `page_by((priority,id), ...)` reads on real PostgreSQL, SQLite and MySQL.
Configure official Connector/C files as in experiments/mysql/README.md. See
[the prioritized parity plan](PARITY.md). This is Cargo public-import runtime
evidence; the native MySQL linked diagnostic is explicitly unproved and does not
replace native package/theorem acceptance.

MySQL fixture bootstrap is the static `mysql-bootstrap.sql`, executed by the
harness through the mysql CLI text protocol before the public Cargo consumer.
MySQL 8.4's prepared-statement whitelist supports CREATE TABLE but excludes CREATE
TRIGGER ([official source](https://github.com/mysql/mysql-server/blob/8.4/sql/sql_prepare.cc)).
Application queries/writes still use bound prepared statements; there is no driver
fallback or guard relaxation. Setup failures are fatal and phase-labelled. The
protocol-routing fix needs hosted engine revalidation; local stub tests establish
dispatch/error handling only.
