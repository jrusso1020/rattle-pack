# Provisional public native MySQL package

Public API: `pack_mysql_native::Mysql` implements pack_db Database/Session/
WriteSession. `//experiments/mysql/native:pack_mysql_native` generates sibling
modules from the existing audited sources, including the Cargo-owned renderer.
No driver implementation is copied into the external application. This is an
unverified package candidate, not a published/fully proved native adapter.

`BAZEL=/absolute/pinned/bazel RATTLE=/absolute/upstream/rattle MYSQL_TEST_PORT=PORT
python3 examples/native-mysql-consumer/check.py` exports committed source into a
clean vendor directory, creates an external main module, analyzes first, then
requires complete dependency theorem/typing and consumer conditional verdict.
It audits exactly eight premises before separate-process create/verify. No
unproved mode or bypass is available. The source must be committed before export.

Precondition: disposable loopback MySQL8.4, fresh public database, and a fresh
`native_consumer(id BIGINT PRIMARY KEY,value BIGINT NOT NULL) ENGINE=InnoDB` table.
Use the pinned official image from experiments/mysql/check.py; schema setup is
explicitly outside Session (no migration guarantee). Configure matching official
Connector/C system headers at /usr/include/mariadb and libmariadb for Bazel C deps.
The application inserts explicit ID7, actually inserts ID8 then rolls back, and
checks only ID7/value11 after process reopen. It uses public imports and typed
models, not registry calls or hand-copied modules.

Local exact application-body smoke with import/module wiring adapted to staging
passed pinned bodies compilation; this does NOT validate separate package imports,
Bazel generated labels, library typing, full theorem or eight-premise verdict.
Those remain pending. Existing runtime adapter evidence is preserved, not promoted.
The row decoder now independently rejects >8192-byte fields as well as malformed
length/count/trailing data. Any parser/copy error flows through Session.run and
poisons later operations/commit. Original seven foreign signatures remain intact;
only mn_rows is the explicit eighth length-bounded copy premise. SQL atomicity,
server behavior and trusted C ownership are not established by that length bound.

One coordinated hosted acceptance plan: first analyze exact target graph and record
source SHA256 inventory/HEAD/tree plus pinned compiler/Bazel/Connector versions.
Verify baseline/common source equivalence and authenticated successful-main cache
provenance before reuse; no private/branch cache assumptions. Use the reviewed hard
12GiB RAM/16GiB swap/65-minute cgroup guard, one attempt, preserving OOM/logs/axioms.
Require library theorem+typing, dependent consumer verdict, exact eight-premise
list, and real persistence acceptance. No workflow or hosted run is added/executed
here, and no shared proof manifests/default gates are changed. Missing dependencies
must stop before an expensive repeat, not be axiomatized away.
