# Public analysis-only diagnostic

The branch-only sqlite-action-analysis workflow runs once on initial owner push to
sqlite/package-action-analysis-1; it has no PR/main/manual event, read-only contents
and a 20-minute job timeout. It reuses hash-pinned Bazel9.3.1 and Rattle3237 setup.
No workflow was executed locally or remotely for this checkpoint.

The helper allows only aquery and fixed model-tests targets. It rejects unexpected
branch/base and records HEAD/tree, pins, raw graph hashes, exact action keys and
normalized graphs (arguments, artifacts, path fragments and dep sets included).
Root-module and fresh external sqlite_acceptance module analyze the SAME source
checkout and exact toolchain override. It reports key-set equality, not cache
trust or proof success. External-module action paths may differ despite identical
source hashes. Graphs contain public repository/toolchain data and runner-local
paths; no credentials, user data, environment dump or private content is exported.
Analysis can resolve/fetch repositories but cannot run compiler/build actions.
Missing graphs/actions/keys fail closed; stderr and partial raw graphs are kept.

Local command/provenance/selector stub tests and actionlint passed. Actual Bazel
analysis remains unmeasured because Bazel is absent locally. This diagnostic does
not retry model.tests OOM, change ten SQLite premises, authorize cache restoration,
or implement a new proof decomposition. Review action-key/argument/input-path
results alongside original cgroup memory evidence before proposing any proof run.
The report preserves raw action keys and raw graphs as identity evidence;
normalization is explanatory only. Equal key sets identify candidates, never a
cache hit or reusable-cache verdict. Input-provenance.json records tracked source
content digests and actual Bazel/compiler binary hashes. Full transitive input
content/toolchain provenance still requires separate validation before cache use.
Before any aquery, the helper requires source equality to the exact base, excluding
only these four diagnostic files. A changed proof/source input fails before graph
execution. This compares model-tests graphs only; it does not measure the final
package-consumer proof closure or claim all downstream action keys are equal.
