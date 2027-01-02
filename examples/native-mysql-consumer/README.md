# Provisional public native MySQL package

Public API: `pack_mysql_native::Mysql` implements pack_db Database/Session/
WriteSession. `//experiments/mysql/native:pack_mysql_native` generates sibling
modules from the existing audited sources, including the Cargo-owned renderer.
No driver implementation is copied into the external application. This is an
unverified package candidate, not a published/fully proved native adapter.

`BAZEL=/absolute/pinned/bazel RATTLE=/absolute/upstream/rattle MYSQL_TEST_PORT=PORT
MYSQL_PROOF_PHASE=main python3 examples/native-mysql-consumer/check.py` exports committed source into a
clean vendor directory, creates an external main module, analyzes first, then
requires complete dependency theorem/typing and consumer conditional verdict.
It audits exactly nine premises before separate-process create/verify. No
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
Bazel generated labels, library typing, full theorem or nine-premise verdict.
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
Require library theorem+typing, dependent consumer verdict, exact nine-premise
list, and real persistence acceptance. No workflow or hosted run is added/executed
here, and no shared proof manifests/default gates are changed. Missing dependencies
must stop before an expensive repeat, not be axiomatized away.

## Isolated Actions acceptance

native-mysql.yml provides a read-only owner/path-filtered PR or exact-head manual
gate. It uses pinned Bazel9.3.1/Rattle3237 with checked standard-library evidence,
Ubuntu24 libmariadb-dev (actual installed versions recorded), and immutable official
MySQL8.4.13 image. Actual SELECT VERSION() is recorded separately. Connector/C is
a trusted Ubuntu system dependency, not a claimed independently pinned artifact.
No proof cache is restored or uploaded; changed model source makes old seeds
ineligible. One fresh external build must establish all dependency theorem/typing
and consumer verdict obligations. Exactly nine assumptions are audited before
typed CRUD, no-op update, rollback, unsupported/duplicate poisoning and reopen.

The isolated MySQL systemd guard verifies actual12GiB RAM/16GiB swap limits,
3900s deadline, nonroot identity, visible ancestor/host headroom and kernel OOM
kill-group before fixed-command startup. Failure/OOM/timeout is incomplete failure.
Cleanup stops the exact service and checks inactive/failed status before removing
the1GiB disposable engine and temporary swap. Source head/tree/file inventory,
archive digest, tools/packages/server/image identity, configured graph, build logs,
actual verdict artifact, assumptions and memory telemetry are retained on failure.
No SQLite guard/workflow, shared source or proof manifest is modified.

Local actionlint, five guard tests (including missing kernel control, bad group,
OOM, deadline and cleanup invocation), source/assertion checks and synthetic
analysis-failure retention passed. Actual Linux package/cgroup/proof/engine CI
has NOT run. A cold model theorem may still exhaust the hard budget; no blind
retry or passing-proof claim is authorized by this patch.

The gate now saves cquery default and _validation output roots, then validates only
their reachable aquery producer/input closure. Required library theorem/typing,
ordinary test theorems, consumer theorem/verdict and reachable C compile sources
must be present; unrequested sibling actions do not count. Pinned Rattle programs
type-check within verdict rather than a separate consumer.typing action. A linked
model-test requirement, missing inputs/producers, ambiguity or cycles fails closed
before proof. The ordinary model validation remains required, not disabled.

Bazel runs --batch with a fresh isolated output base. The outside supervisor tracks
the service PID and its descendants/known surviving children, verifies their actual
service cgroup before startup and while active, and refuses live visibility loss
or observed escape. It reads command lines only for selected descendants, not
unrelated host processes. ENOENT/ESRCH is ignored only if that PID has vanished.
This polling monitor cannot guarantee detection of every short-lived or reparented
process between samples; it is not a zero-escape security proof. Nonroot dedicated
cgroup hard limits, batch execution and fixed trusted commands remain essential.


The proof-enabled consumer create path also calls the same typed ticket-page
function as the three-engine Cargo fixture. Bazel exports that source from
examples/portable-db and copies both main.rs and ticket_pages.rs into generated
siblings; no query logic is duplicated. The native MySQL workflow bootstraps
public.portable_tickets outside application transactions. Existing CRUD, no-op
update, rollback and second-process verification remain in the same acceptance.
The gate still requires its full conditional build and exact nine foreign
premises; the unproved linked diagnostic is not a substitute.

The same generated-source gate now includes ticket_edits.rs: versioned update plus
exactly one history row, stale/Missing classification, duplicate-append rollback,
MAX bounds and second-process verification. The nine premises and full conditional
build requirement are unchanged; matching engine diagnostics are not theorem proof.

The generated-source gate also imports scalar_values.rs unchanged: typed bool,
omitted defaults, explicit NULL, empty/UTF8 text and mixed NULL/version parameters
are checked again after process reopen. Raw native NULL binding is not enabled;
validated typed NULL is rendered structurally as SQL NULL.

### P3 acceptance consumer partition

The combined consumer exhausted the existing hard budget in hosted run52315919897.
The P3 repair partitioned acceptance into two smaller applications:
main retains CRUD, pages and version/history/rollback/poison; scalars alone imports
the exact shared scalar_values fixture for bool/default/NULL/empty/UTF8/predicates/
mixed-version and create/reopen. Each uses public pack_db/pack_mysql_native,
unchanged nine premises and target //:consumer in its own external workspace and
fresh output base. Each repeats configured-root closure validation, exact ordinary
model identity/disk-hit preflight, complete proof/verdict/axiom audit and runtime.
The P4 partition below extends this layout with a third generated application.

The SAME single systemd service's3900-second total deadline and12GiB/16GiB caps
cover every phase together. Per-command monitors cannot extend that outer budget;
no second65-minute service or higher limit is introduced. Fresh typing/linking and
new application proof obligations remain required. No scalar checks are dropped.
This is source-only repair: local static/guard checks pass, but neither split
consumer theorem nor engine execution has run here. Fit within the original
aggregate budget remains unmeasured; OOM/timeout is still failure, never bypassed.

### P4 generated application partition

Generated identity/default readback is a third independent external application,
using the unchanged shared generated_values fixture. It preserves no-op/duplicate,
rollback and reopen checks plus the side-table trigger distinct identity, explicit
caller identity, missing identity rejection and unsigned-overflow rollback checks.
Default model consumers audit nine named foreign premises: generic shared write code
can reach mn_insert_metadata even when an application does not request generation.
This new C metadata contract is trusted, not proved C or SQL semantics. Earlier
eight-premise results do not establish this changed adapter.

Reports main/, associations/, nested/, savepoint/, owned/, driver/, scalars/ and generated/
each require complete configured closure,
authenticated model-cache preflight, library typing/theorem and application verdict,
then two-process engine acceptance. CI runs these independent table/fixture scopes
as a fixed parallel matrix with fail-fast disabled. Each job retains its own
3900-second service and 12 GiB RAM/16 GiB swap limits. The required aggregate
accepts only all eight successful exact-head/tree/full-source-inventory receipts,
the exact eight scenario receipts assigned to their fixed shard, the mandatory
raw-driver receipt and the typed receipt only on its existing authorized branch.
Retries replace only the uniquely named artifact for that fixed phase; stale or
missing receipts remain failures.

Direct `check.py` invocation requires an explicit selection, with the same pinned
compiler, authenticated cache, MySQL bootstrap and environment as the guarded CI
entry point:

```sh
MYSQL_PROOF_PHASE=main python3 examples/native-mysql-consumer/check.py
MYSQL_PROOF_PHASE=associations python3 examples/native-mysql-consumer/check.py
MYSQL_PROOF_PHASE=nested python3 examples/native-mysql-consumer/check.py
MYSQL_PROOF_PHASE=savepoint python3 examples/native-mysql-consumer/check.py
MYSQL_PROOF_PHASE=owned python3 examples/native-mysql-consumer/check.py
MYSQL_PROOF_PHASE=driver python3 examples/native-mysql-consumer/check.py
MYSQL_PROOF_PHASE=scalars python3 examples/native-mysql-consumer/check.py
MYSQL_PROOF_PHASE=generated python3 examples/native-mysql-consumer/check.py
```

There is no implicit all-phases default. Complete acceptance requires all eight
phases and their exact-source receipt aggregation. Direct invocation does not
install the hosted resource guard; use `hosted_guard.py` for bounded execution.
No new native verdict or engine result is established by source/guard tests alone.

Fixed scenario ownership: main runs CRUD/pages/history, associations runs
association/join, nested runs nested_create, and savepoint runs savepoint_recovery.
Owned runs only owned_optimistic; the original history helper is restored.
Driver always runs private raw acceptance and runs typed acceptance only under the
unchanged owner-branch predicate. Scalars and generated are unchanged. Every job
has its own disposable engine and authenticated source/cache evidence. The split
does not alter any proof action, assertion, premise or per-service resource limit;
actual hosted shard fit remains to be measured.
