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
