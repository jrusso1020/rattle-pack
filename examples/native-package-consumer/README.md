# PROVISIONAL native package consumer

This implements the proposed public `pack_sqlite::Sqlite` API, not a verified or
published package. The library target is `//native/sqlite:pack_sqlite`. It reuses
unchanged audited adapter sources through byte-preserving generated siblings;
there is no second driver implementation. The pinned compiler rejects #[path]
pointing to .rt, so genrule supplies the ordinary sibling module layout.

For a fresh external workspace, copy this example's MODULE/BUILD/src/check.py,
then set MODULE's local_path_override to an absolute exact reviewed rattle-pack
checkout. This is a Bazel source dependency, not a steady-state custom installer.
Configure the pinned Rattle module/toolchain exactly as existing repository Bazel
consumers require, with system SQLite headers/library and C compiler available.
Run `python3 check.py` in that workspace. It invokes normal `bazel build //:consumer`
without an unproved flag, then executes create and verify in separate processes
against a disposable persistent SQLite file. Only plain persistent paths work.

The binary depends on public pack_db and pack_sqlite and enumerates exactly ten
foreign contracts. C/SQLite remains trusted; library theorem and typing followed
by dependent consumer theorem/conditional verdict are mandatory. Bounds contracts
do not prove SQL semantics. No extra axioms, stock proof changes or bypass flags
were added. Existing native acceptance remains separate and unchanged.

Local source-closure checks passed. Direct pinned compiler smoke discovered and
reproduced the .rt path limitation, then confirmed the generated layout gets past
module resolution and stops on absent pack_db/pack_model interfaces. This host
has no Bazel executable; dependency interfaces/theorems/typing, rule analysis and
full package build are UNVERIFIED. These files must remain provisional until one
coordinated Linux run validates package analysis, complete dependency proof closure,
consumer conditional verdict and real-engine persistence. Use the reviewed
12GiB RAM/16GiB swap/65-minute hard guard, one attempt, preserving logs/axioms.
Do not count missing-tool failure or runtime-only diagnostics as proof success.

## Repeatable guarded gate (provisional)

`scripts/native-sqlite-package` exports the exact committed source with git archive,
creates a separate external main module and resolves both dependencies through
absolute Bazel module overrides into that clean exported source package. It does
not depend on sibling checkouts or copy adapter modules into the application.
BAZEL and RATTLE explicitly identify the pinned Bazel binary/upstream Rattle root.
The gate analyzes with --nobuild first, then builds the full conditional consumer;
Bazel must produce required dependency theorem/typing closure before its verdict.
It audits exactly ten emitted foreign assumptions and runs create/verify in two
processes against a fresh file. The consumer reserves the same explicit 512KiB
foreign stack as the HTTPS precedent. None of these files sets proved=False.

The new native-sqlite-package.yml uses the hash-pinned Bazel9.3.1 and compiler
3237c1496 Linux setup from main a5ef91d6 HTTPS; checked standard-library evidence
is imported through --define checked=take. Newly changed packages/consumer still
require their own proof. Shared systemd supervision enforces 12GiB RAM/16GiB swap
and 65minutes, with the existing safety preflight and OOM telemetry. Package mode
selects a fixed acceptance command; ordinary native acceptance remains default.
Read-only path-filtered owner/native-branch CI and exact-head manual dispatch are
available for coordinated review after CI04 integration. Do not dispatch both
native suites concurrently or bypass the guard. No hosted run was started here.

Local actionlint, five resource-guard checks, source wiring/105-input audit and
Python syntax passed. Bazel analysis, generated labels, public imports, foreign
image linking, complete proofs and real package persistence remain UNVERIFIED
because Bazel is absent locally. The previous staged source runtime evidence does
not substitute for this package acceptance. One coordinated hosted attempt is the
next measurement, not a claim of already-shipped package support.
