# Functional testing and contracts

Tier 3, reviewed before implementation. Baseline v0.1.0 at f56a192, main and origin identical and clean. Isolated worktree feat/verified-testing. The original proof demo only established a standalone subtraction fact. See [upstream dialect rules](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/tests/dialect/README.md), [contract guide](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/GUIDE.md), and the previous release plan and CI.

## Acceptance gates in priority order

- P0 check executor. Add structured assertion failures with useful difference locations, seeded generators beyond bytes, direct replay and shrinking. Exercise boundary and reproducibility cases and retain old case vectors.
- P1 transport executor. Enumerate finite fault alphabets and schedule lengths without a silent cutoff, expose replay and minimize failing schedules. Combine with payload generation and run the saved witness in a second process.
- P1 frame executor. Strengthen protocol framing with executable, specified byte order and state transitions. Require bounded decoding, preservation of accepted messages, independent tests for every split, invalid lengths and EOF.
- P1 integration. All three packages must depend on actual Rattle functions with nontrivial mathematical postconditions for their core behavior, checked with AnTT. Prove exact results, progress and byte preservation wherever used. Add per-package negative controls that specifically fail their goals, including dropped, duplicated and reordered bytes. Document exactly which APIs have which proofs, distinct from compiled safety and finite tests. Demo diagnostics, fault discovery, shrinking, cross-process replay and the repair.
- Release. Audit whole diff, run compatibility, proof-enabled examples, mutation controls, native Bazel tests and downstream client on the public workflow. Publish a tagged source preview only after passing gates, retaining v0.1.0 as rollback.

## Review and non-goals

A separate model or equivalent handwritten Rust implementation could drift. Use .rt implementations in the call path with mechanically checked compatibility views for Cargo. Keep source transformations narrow and reject unknown forms. Check an actual linked executable and mutations, never count a parser error, timeout, unexpected compiler exit or arbitrary name match as proof. No new axioms, foreign dependencies, remote untrusted inputs, publishing credentials, committed caches or logs of private payloads. Bound work before multiplying schedule counts or allocating. Treat malformed witnesses as errors. Keep failures deterministic and let callers limit reporting. Verify stale reproductions and errors in the harness. Preserve independently consumable crates, and avoid broad claims about every possible predicate or a real operating system. HTTP, deployment and replacing the compiler remain out of scope. Revert the affected commit and keep the prior release if checks regress.

## Evidence
