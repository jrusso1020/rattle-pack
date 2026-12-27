# Native package imports: current boundary and next acceptance

A Rattle application should ultimately import `pack_db::Database` and a public
`pack_sqlite::Sqlite`, then build a normal `rattle_binary`. Today only the first
package exists as a Bazel library. The SQLite adapter is an audited source target;
its installer provides a reproducible independent source closure. That distinction
matters: an independent installed application has runtime evidence, but is not yet
a separately verified native SQLite package.

| Route | Available now | Proof obligation |
|---|---|---|
| `pack_db` Bazel dependency | Public `//crates/db:pack_db` | Existing library theorem and typing |
| Installed SQLite source app | Reviewed installer + `adapter/run.py` | Application's complete theorem and ten-premise verdict |
| Separate SQLite Bazel dependency | Not provided/validated | SQLite library theorem/typing, then dependent application verdict |

## Evidence from the pinned API

Inspected compiler source revision `3237c1496bb7566637d2bacf51c67d8c984d4e56`:

- `bazel/rules.bzl:450` defines `rattle_library` with `cc_deps`; lines463–503
  define `rattle_binary` foreign contracts, conditional verdict and emitted axiom
  list. It rejects foreign code without explicit foreign assumptions (unless an
  explicitly unproved target is requested). An unproved target is not acceptance.
- `bazel/foreign.bzl` propagates `ForeignInfo` and builds linked foreign images.
  Thus C linkage is supported; there is no evidence of an inherently impossible
  SQLite foreign-image boundary.
- Existing `crates/https_client/BUILD.bazel` demonstrates a C-backed public library
  and explicit per-function premises on a consumer. `examples/http-server/` supplies
  an external MODULE/BUILD example importing `@rattle_pack//crates/db:pack_db`.
- SQLite's unchanged adapter instead imports `crate::pack_db` and
  `crate::pack_model`; `scripts/stage` assembles those root modules. It currently
  has neither a public SQLite BUILD target nor independently verified library
  theorem/typing artifacts. A separate package must bridge those names through
  library-root aliases or reviewed import changes; moving files alone is not a
  verified dependency.

The local workspace has no `bazel` or `bazelisk` executable (`command -v` returned
no result). The pinned compiler installation supplies compiled libraries and
step arguments, not a configured external-package Bazel workspace. No package
analysis/build was run, and no untested BUILD target is presented as supported.
This is a tooling/verification gap, not an upstream compiler impossibility claim.
Existing model-package contracts are insufficient: its theorem/typing must pass
before downstream package composition can count as proof. Same-crate partial
function theorem merging previously failed with duplicate `global::extern-Held`;
that failure does not rule out proper package composition.

## One next hosted acceptance, coordinated separately

Prepare one reviewed public `pack_sqlite` library with the unchanged C shim as a
`cc_library` (`-pthread`, system SQLite), explicit `pack_db`/`pack_model` deps and
library-root aliases for the existing source imports. A fresh external MODULE
consumer must use normal package labels and a `rattle_binary`, listing exactly
`ps_open`, `ps_close`, `ps_prepare`, `ps_bind`, `ps_step`, `ps_copy`, `ps_finalize`,
`ps_shape`, `ps_script`, `ps_in_transaction` under the library's boundary namespace.
Do not add a wildcard axiom or infer SQL semantics from memory/length contracts.

The single acceptance must include package analysis, exact dependency theorem and
typing closure, consumer conditional verdict/axiom audit, then real PostgreSQL and
SQLite NotesLite behavior/reopen. Use the reviewed hard 12GiB RAM/16GiB swap,
65-minute service guard; preserve failure/OOM telemetry. No repeat identical OOM,
no runtime diagnostic counted as theorem, and no extra hosted attempt authorized
by this document. First reproduce missing Bazel/package analysis locally in a
proper toolchain environment; don't spend a proof run on unresolved labels.

Until that acceptance exists, use the documented installer and explicit pinned
RATTLE_HOME. It vendors source rather than downloading a published SQLite package;
custom application inventories and proofs belong to the application. The source
workflow is honest and reproducible, but does not promise ergonomic package
installation or inherit a verdict after an entry-point change.
