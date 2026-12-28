# Portable parity priorities

A shared typed API does not establish equal engine behavior. SQLite's ten and
MySQL's eight foreign premises are conditional native boundaries, not proofs of C
or SQL semantics. Cargo engine checks and native theorem acceptance are distinct.

| Priority/capability | PostgreSQL | SQLite | MySQL | Acceptance before promotion |
| --- | --- | --- | --- | --- |
| 0: filters/order/keyset | Existing predicates/page_by | Common scalar path | This slice adds scalar comparisons/boolean groups/order | Same scoped two-page tickets, duplicate priorities, unique final ID |
| 1: versioned edit/history | Notes/Dispatch established | Notes common subset | Descriptor excludes guarded/version writes | Same atomic edit/history and stale unchanged; next, not this slice |
| 2: scalars/NULL | Rich typed values | Text/NULL mapping, engine constraints differ | ID/integer subset established | Per-type roundtrip, invalid conversion and size boundaries |
| 3: generated keys/defaults | RETURNING/defaults | RETURNING/SQLite identity differences | Explicit caller ID plus actual readback | Actual returned defaults/identity, precision/UUID differences explicit |
| 4: associations/joins | Typed joins/preloads | Some reads; per-parent limits differ | Explicitly unsupported | Same scoped parent/child cardinality and missing rows |
| 5: nested writes | Rich operations backed by PG | Full parity unestablished | Source/compound/guard paths excluded | Atomic parent/child failure and ownership |
| 6: bulk/upsert | Bulk/ReturningSession | No equivalent promoted capability | No equivalent promoted capability | Actual affected counts, conflicts and returned rows |
| 7: migrations/savepoints | Versioned runner/transactions | MigrationSession/SavepointSession, atomic failure tests | Bootstrap only; neither trait exposed | MySQL partial-DDL/ledger recovery must be explicit, not simulated rollback |
| 8: streaming/pools/errors/tx | PG-specific APIs | Private connections/coarse errors | Private handles/coarse errors | Distinct cancellation/isolation/lifecycle and classification guarantees |

NULL ordering and locale/collation-sensitive comparison are deferred. ILIKE,
arrays, locks, aggregates/windows/recursive SQL and backend operators require
separate capability acceptance. Generic AST presence is not a portability claim.

## This slice

`src/ticket_pages.rs` uses one all-ID ticket model and one generic application
function with ordinary public package imports. It uses existing
`Select::page_by((priority,id), (Asc,Asc), after)`, not offsets or another paging
DSL. Bound queue9 excludes queue8; insertion is shuffled and priorities repeat.
Expected pages are exactly [1,2] and [3,4], with no overlap or missing scoped rows.

`python3 examples/portable-db/check.py` builds a fresh external Cargo consumer once
and executes the actual pages CLI on PostgreSQL, SQLite and MySQL. Backend setup
and bootstrap SQL differ; application source does not. Configure matching official
Connector/C development files as documented in experiments/mysql/README.md.
Containers/files are disposable synthetic fixtures. These are Cargo runtime checks,
not a native proof verdict or full backend-parity claim.

MySQL lowers validated scalar eq/gt/lt, AND/OR, nonnullable cursors and ordinary
ASC/DESC ordering directly with bound values. Unsupported forms reject before
execution, without rewriting SQL or silently omitting predicates. No-op update
behavior is unchanged. Native grouping now has a bounded balanced-depth guard, allowing opening groups
only after WHERE/AND/OR or another opening group; function/subquery/comment/control
restrictions remain. The exact guard negative check and real linked native MySQL
page diagnostic passed. That staged diagnostic is --unproved and uses shared
source modules, not a passing ordinary native package/theorem gate.

The mysql/native- branch route applies the existing conditional MySQL workflow.
SQLite native lifecycle/package gates also apply on that route for shared DB edits,
with owner/repository checks and resource/premise requirements retained. Eligibility
is not evidence of execution. No full proof/hosted action or blind proof-manifest
refresh is included. Changed shared bytes still require exact-source native gates.

Exact-input review: the unchanged SQLite manifest currently rejects this slice's
shared source digests (select.rs, select/predicate.rs and select_tests.rs). This is
an unsatisfied gate, not a passing native verdict. Review those three digest changes
against frozen source and run the normal applicable conditional/package gates;
do not blindly refresh hashes or skip validation. MySQL's eight foreign premises
and SQLite's ten remain unchanged. No proof manifest is modified in this slice.

The native guard also requires one SELECT token, so balanced grouping cannot open
an unreviewed scalar/subquery SELECT path. Exact-helper negative cases include
nested SELECT with/without whitespace, function calls and unbalanced/empty groups.
This conservative raw-SQL guard is not a general SQL parser or feature guarantee.
