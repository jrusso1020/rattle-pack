# Native NotesLite: one typed service, two engines

This minimal note-state example uses one model/service implementation for native
PostgreSQL and SQLite: create, typed read, revision with optimistic lock version,
stale conflict, child Revision insert followed by deliberate transaction failure,
child absence, delete, and re-create followed by independent process reopen. The
compact note payload is a boolean state; it is not the full Notes HTTP application.
Only backend setup and migration field types differ. SQLite accepts persistent
plain paths only, not :memory: or file: URIs.

    RATTLE_HOME=/absolute/pinned/rattle python3 examples/native-noteslite/check.py

To exercise the identical native binary/service on a disposable PostgreSQL server,
set NOTESLITE_PG_PORT to its loopback trust-auth port. The app uses postgres user
and database. Use scripts/postgres-image for the pinned official image; no user
or external-service data is required. The PostgreSQL pg_wire path uses the native
standard library I/O and the same imports/image construction used by the existing
shared SQLite target; no additional foreign contracts are introduced.

check.py installs a fresh independent consumer with the reviewed installer, then
replaces only its application entry point and generates its own SHA256 proof-input
inventory. No sibling checkout or hand-copied adapter modules are used. The new
inventory verifies source closure, NOT a theorem. The build deliberately uses
runtime-inputs-only followed by an explicit --unproved diagnostic link. Neither
step meets the native conditional proof gate, and no application proof verdict is
claimed. Ten existing SQLite premises remain unchanged; proving this changed
application requires its own full theorem and conditional verdict.

Observed evidence: SQLite full exercise/reopen passed, and that exact binary
also exited 0 for both
PostgreSQL exercise and verify against a disposable official postgres16-bookworm
container pinned by scripts/postgres-image. Official MySQL docs fetched HTTP200.
No full theorem, hosted job, remote write or release was run. Stock adapter,
PostgreSQL sources, and stock proof-input manifest are unchanged.
