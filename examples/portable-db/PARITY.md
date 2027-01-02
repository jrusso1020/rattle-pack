# Portable parity priorities

A shared typed API does not establish equal engine behavior. Default ordinary
native consumers use ten SQLite or nine MySQL foreign contracts. The explicit
MySQL savepoint target uses ten; mixed ordinary-plus-typed MySQL consumers use
their audited twenty-one-contract set. These counts are consumer-specific, not
global adapter guarantees: exact actual receipts are authoritative. Conditional
native contracts do not prove C or SQL semantics. Cargo engine checks and native
theorem acceptance are distinct.

## Current merged scope

The verified merged acceptance work through main `6ad0e2bb` covers the following
bounded subsets. This is later merged source/acceptance status, not a new published release
or production-complete parity. A prior v0.6.0 release already exists. Per-source conditional receipts remain authoritative;
compilation, runtime and native proof are different evidence.

| Capability | PostgreSQL | SQLite | MySQL |
| --- | --- | --- | --- |
| Bounded scalar CRUD, explicit/default/generated values | Supported driver; accepted fixtures | Experimental accepted subset | Experimental accepted subset with exact readback/metadata restrictions |
| Scoped children, batched/two-level preload, ranked top-N, two-slot inner/left joins | Supported API | Experimental accepted shapes | Experimental accepted shapes; no arbitrary join/window SQL |
| Nested create/owned child update/delete; owner+version UPDATE | Supported API | Experimental accepted application cases | Experimental exact admitted predicates, current locking classification and rollback cases |
| Typed Binary insert/find/update and owned transactions | PostgreSQL-specific transport | Explicit typed adapter subset | Explicit typed adapter subset; legacy generic Binary remains rejected |
| SavepointSession | Supported driver | Experimental accepted subset | Explicit opt-in feature/target, same connection and fail-closed recovery |
| Versioned Delete | Existing API; new owned fixture hosted acceptance pending | Generic id+owner+declared-version fixture verified locally | Experimental exact id+owner+declared-version comparison implemented; engine/formal acceptance pending |
| Count-only plain multi-row INSERT | Existing BulkSession API | Experimental local acceptance | Experimental implementation; engine/full native acceptance pending |
| Multi-row returning; named-target upsert | Existing engine-specific APIs | General promoted parity absent | Unsupported equivalence; no per-row emulation or ON DUPLICATE KEY substitution |
| Migrations/pools/streaming/isolation | PostgreSQL-specific APIs | Documented adapter-specific migration/savepoint scope | No atomic DDL migration claim; no pool/streaming/isolation parity claim |

Keep documented row/binding/result limits, accepted schema/trigger constraints,
backend NULL/collation semantics, exact source/cache/premise/runtime receipts and
native opt-in target selection. The fixed MySQL shard union must still validate
all scenarios, raw acceptance and conditionally required typed acceptance.

Next practical audit: genuine bounded BulkSession count semantics and structural
multi-row transport. Named conflict targets remain unsupported on MySQL; neither
per-row RETURNING loops nor ON DUPLICATE KEY substitution establish equivalence.
MySQL DDL implicit commits remain incompatible with atomic MigrationSession installation.

## Historical acceptance milestones

The entries below retain the constraints and evidence known when each slice was
introduced. Their local-only/pending statements are historical, not the current
merged acceptance summary above. They remain useful for exact scope and provenance.

| Priority/capability | PostgreSQL | SQLite | MySQL | Acceptance before promotion |
| --- | --- | --- | --- | --- |
| 0: filters/order/keyset | Existing predicates/page_by | Common scalar path | This slice adds scalar comparisons/boolean groups/order | Same scoped two-page tickets, duplicate priorities, unique final ID |
| 1: versioned edit/history | Notes/Dispatch established | Common versioned path | Explicit id+version guarded update subset | PARITY02 same update/history, Conflict/Missing, forced append rollback and reopen; native proof pending |
| 2: scalars/NULL | Rich typed values | Bounded common subset | PARITY03 caller ID, bool, bounded UTF8/NULL/empty | Exact typed values/defaults/reopen; richer types remain separate |
| 3: generated keys/defaults | RETURNING/defaults | RETURNING/SQLite identity differences | Explicit caller ID plus actual readback | Actual returned defaults/identity, precision/UUID differences explicit |
| 4: associations/joins | Typed joins/preloads | Some reads; per-parent limits differ | Explicitly unsupported | Same scoped parent/child cardinality and missing rows |
| 5: nested writes | Generic NestedDraft | Create and narrow owned update accepted locally | Narrow id+owner update implemented; fresh engine/proof pending | Atomic parent/child failure and ownership |
| 6: bulk/upsert | Bulk/ReturningSession | No equivalent promoted capability | No equivalent promoted capability | Actual affected counts, conflicts and returned rows |
| 7: migrations/savepoints | Versioned runner/transactions | MigrationSession/SavepointSession, atomic failure tests | Bootstrap only by default; opt-in SavepointSession provisional | MySQL partial-DDL/ledger recovery must be explicit, not simulated rollback |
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

Exact-input review: the first slice's unchanged SQLite manifest rejected three
shared digests (select.rs, select/predicate.rs and select_tests.rs). Acceptance
hardening updates only those three reviewed digests, retaining all 106 source keys.
The identity checker now passes and negative tests reject an unreviewed mutation
and added source. This is source identity acceptance, not a theorem verdict.
At PARITY01, SQLite's ten and MySQL's then-eight premises and resource guards were unchanged;
normal exact-source conditional/package proof gates remain outstanding.

The native guard also requires one SELECT token, so balanced grouping cannot open
an unreviewed scalar/subquery SELECT path. Exact-helper negative cases include
nested SELECT with/without whitespace, function calls and unbalanced/empty groups.
This conservative raw-SQL guard is not a general SQL parser or feature guarantee.


The proof-enabled independent native MySQL consumer now calls this same exported
source during its existing create/verify gate, through generated sibling main and
fixture modules. The workflow provisions its synthetic ticket table; existing
CRUD/no-op/rollback/reopen acceptance is retained. No query logic is copied into
a second fixture, and an unproved diagnostic cannot satisfy this gate. That full
native package run has not been executed by this acceptance-hardening change.


## PARITY02 version/history fixture

The ordinary consumer also imports one ticket_edits source unchanged for all three
engines. Successful edit returns actual version2/payload20 and exactly one matching
history row. Stale edits (including expected MAX) and a missing ID produce distinct
checked outcomes without history. Duplicate history ID forces failure after the
parent update and rolls both back. A matching MAX version fails without overflow
or history. A second process checks payload, version, history count/content and MAX
seed unchanged. Existing no-op plain-update acceptance remains separate and intact.
DDL/bootstrap runs outside application edit transactions, with explicit InnoDB
setup on MySQL. No savepoint, versioned delete or new error-normalization guarantee
is added. Full native package/proof gates remain required after runtime checks.

PARITY02 updates only the reviewed select.rs and write/descriptor.rs SQLite input
digests; all 106 keys are retained and mutation/scope negatives still reject.
That accepts source identity only. The earlier eight-premise MySQL checkpoint and ten SQLite premises,
resource bounds and full conditional/package proof requirements remain unchanged.

## Transaction snapshot concurrency audit

The resumed PARITY02 fixture holds a transaction open, reads its ticket, lets a
separate connection commit a delete or versioned edit/history, then attempts the
stale edit on that original transaction. MySQL's default REPEATABLE-READ was checked
explicitly. Before repair, the real delete case returned Conflict instead of Missing:
the locked write saw current absence but the existence probe reused an old snapshot.

Only guarded checked-write miss classification now uses a current locking
SELECT1 LIMIT1 FORUPDATE, through a private fetch mode called from write/lookup.rs.
Ordinary public exists is restored to a nonlocking consistent read: in one held
REPEATABLE-READ transaction it can correctly retain its earlier snapshot after a
peer deletion. The focused MySQL regression sets a one-second peer lock timeout,
proves that deletion proceeds, verifies the held exists snapshot stays true, then
checks a fresh factory exists returns false. This is not a new public hook/facade.

The guarded-miss probe retains record/range locks until commit/rollback, without
changing global isolation. Native validation still admits only its exact qualified
table/bound-WHERE/fixed-suffix shape; general locking SQL remains rejected. The
original parameterized SQL executes unchanged; suffix stripping is validation only.

The peer-delete fixture uses an independent unversioned client model on a fresh
no-history row. It does not add versioned-delete support. The peer edit uses the same
application edit/history transaction. Missing/Conflict attempts append no history;
committed peer state and history are checked, then fixture rows are cleaned up.
SQLite BEGIN IMMEDIATE excludes the peer writer: that busy result is asserted,
the first transaction is rolled back and the operation retried serially. It is not
reported as concurrent-writer parity. PostgreSQL/MySQL keep overlapping transactions.
Backend-default isolation is tested, not a uniform isolation-level guarantee.

## Remaining generated-ID and richer-scalar assessment

No additional implementation is added by this assessment beyond PARITY03 below.
MySQL still requires a caller ID.
A generated-key increment needs authoritative per-statement driver metadata on the
same owned connection, checked unsigned-to-positive-Id conversion and declared model
identity/default semantics. MAX(id), guessed IDs, stale session LAST_INSERT_ID state,
and fabricated returned records are unsuitable. Read actual omitted defaults back
using that authoritative key; triggers, duplicate/no-insert paths and rollback need
separate real-engine cases and a reviewed native foreign boundary.

Bool encoding is covered by PARITY03. Richer scalar types still need deliberate
metadata/encoding policy: timestamps require zone/precision decisions, UUID defaults
and SQLite rowid reuse remain engine differences. Preserve omitted assignment,
explicit NULL and empty bytes. Nullable keyset ordering/collation and arbitrary
binary, decimal/time values require separate acceptance; caller-ID readback does
not establish their parity. No later implementation belongs in this checkpoint.

## PARITY03 bounded scalar/NULL subset

`scalar_values.rs` is one unchanged typed fixture for PostgreSQL, SQLite and MySQL,
reused by the ordinary native package consumer through generated sibling modules.
It covers caller IDs, nullable booleans, application-owned text limited to 64 UTF8
bytes (including empty, excluding NUL), and server defaults. Standard `Text` keeps
its existing nonblank printable-ASCII rules; binary, decimal, time, generated IDs,
collation and nullable ordering are not promoted.

SQL boolean bindings now use type-derived canonical 1/0. PostgreSQL accepts these
boolean text inputs; SQLite/MySQL receive the same representation. Read codecs
still accept their existing server forms. Text "true"/"false" and embedded JSON
remain text/JSON, never inferred as booleans. Clients inspecting raw boolean bind
bytes see this deliberate representation change.

The fixture distinguishes omitted defaults, explicit NULL, Some(empty text), true,
false and non-ASCII UTF8; it verifies exact typed state after process reopen.
IS NULL/IS NOT NULL reads are explicitly lowered. MySQL renders SQL NULL only for
validated None assignments and omits those placeholders, while Some(empty) remains
a real zero-byte bind. The pending checked-version parameter is separate: its slot
counts non-NULL assignment bindings and is filled before execution. A mixed NULL-
first/versioned update and the final placeholder/no-unfilled-value check cover it.

Native raw Connection None parameters remain Unsupported; typed NULL assignments
work through structural SQL literals, with no reinterpretation of empty bytes or
new bind flag. At that scalar checkpoint, the eight MySQL and ten SQLite premises and resource guards
remain. Connector/C open now explicitly selects utf8mb4 before publishing the
handle and closes on charset failure; this is trusted C behavior, not a proof of
Unicode/SQL semantics. Full native conditional/package proofs remain required.

Defaults in this fixture mean omitted non-key fields with an explicit caller ID.
Auto-ID-only and INSERT DEFAULT VALUES remain unsupported by MySQL. The UTF8
fixture establishes byte roundtrips, not collation or normalization parity.

### Generated identity/default readback (PARITY04)

The Cargo common consumer uses the same `#[generated] id: Id` model and insert
builder with backend-specific identity DDL. PostgreSQL and SQLite use RETURNING;
MySQL captures the successful prepared statement's insert ID and affected-row
count before finalization or another statement. It requires exactly one inserted
row and checks the unsigned ID fits positive `Id` before readback on that session.
A MySQL generated-ID model requires a matching AUTO_INCREMENT primary-key schema.
Omitting a writable caller ID remains unsupported. No MAX query, connection-wide
LAST_INSERT_ID query, contiguous-ID or rollback-reuse guarantee is used.

This slice covers plain single-row inserts with supplied payload and omitted
non-key defaults. All-column DEFAULT VALUES and upsert remain unsupported. Native
MySQL now has a ninth named statement-metadata operation and generated-readback
implementation candidate; focused C mocks pass, while native compilation, engine
execution and the new conditional proof remain pending due to storage exhaustion.
The portable result guarantee excludes triggers: AFTER-trigger changes
can differ between RETURNING and MySQL's subsequent readback.

Validation status: the fresh Cargo consumer passes strict Clippy. SQLite passes
create/default/no-op/duplicate rejection/rollback/reopen; this fixture's INTEGER
PRIMARY KEY reused rolled-back ID 2, which is an observed SQLite-specific result,
not a portable allocation promise. The full pack_db unit, integration and doctest
suite passes. Fresh PostgreSQL/MySQL execution remains blocked by local Docker
storage exhaustion before server startup. The compiled MySQL fixture includes a
side-table trigger with a distinct generated ID, explicit caller-ID readback,
missing-ID rejection and unsigned identity overflow rollback. Those engine checks
remain unverified; run the ordinary portable consumer entry point on a runner
with sufficient storage before accepting this increment. Full scripts/check and
native package proof remain pending. The native metadata extension is separate.

### P5 candidate: calendar Date only

The existing scalar fixture now uses `Option<Date>` for a due date. It exercises
an omitted leap-day default, explicit NULL, common-range endpoints 1000-01-01 and
9999-12-31, a 2024 leap-day edit and rollback of a 1970 edit. Invalid calendar dates
are rejected by the existing Date constructor. Model/app code and queries remain
the same across engines; bootstrap uses DATE. No timezone or time-of-day semantics
are involved. The common range deliberately excludes MySQL zero dates and years
below 1000; the general Date type itself has a wider range.

This candidate changes no core codec or foreign ABI. It reuses the isolated
scalar consumer; main/generated consumers, nine-premise audit, authenticated cache
route and aggregate guard remain unchanged. Its proof resource fit is unmeasured.
Local storage exhaustion prevented Cargo/native builds and real PostgreSQL/MySQL
execution. Python SQLite checks exercise the actual fixture DDL and date text,
NULL/default/update/rollback behavior only; they do not verify pack_db integration.
All three public consumer execution and native proof gates remain required.

The dedicated Portable Date runtime workflow is owner- and mysql/native-branch
scoped and runs the existing public Cargo consumer on pinned PostgreSQL/MySQL
images with Rust 1.100.1. It records the exact Git SHA/tree and serialized tracked
source SHA256 inventory, then requires Date/default/NULL/bounds/rollback/reopen
receipts from all three engines. Missing, stale or incomplete receipts fail closed.
This workflow is independent of conditional MySQL native proof; SQLite Notes HTTP
acceptance does not exercise this Date field. Neither workflow has been run for
this candidate. A local metadata-only Rust check typechecked the actual updated
scalar fixture against cached P4 pack_db crates whose Rust sources are unchanged;
this establishes API/type compatibility, not fresh Cargo linking or engine proof.
The runtime job uses standard hosted storage, temporary consumer targets, disabled
incremental compilation and zero debug-info output to limit disk use. This is a
static resource choice, not evidence that the job has run or fits its deadline.

### P6 candidate: exact Invoice Decimal(18,4) values

One shared Invoice model uses existing Decimal fields with
`#[validate(validate::decimal(18,4))]`. Ordinary typed insert/update/query APIs
reject excessive integer precision or significant fractional scale before I/O,
rather than rounding. Decimal equality accepts equivalent scales; preservation of
display scale is not portable.

Bootstrap uses PostgreSQL NUMERIC(18,4), MySQL DECIMAL(18,4), and SQLite TEXT with
quoted defaults. SQLite NUMERIC affinity can round strings through binary64;
TEXT intentionally preserves exact input. IDs 2/3 carry 900719925474.0992 and
900719925474.0993 (which collide as binary64); the fixture checks each by ID after
reopen, negative fractional values, default versus explicit NULL, edit and rollback.
SQLite SQL numeric equality, ordering, range predicates and arithmetic are not
portable guarantees of this storage choice. Queries order/filter only by caller ID.

The isolated native scalar consumer imports the identical fixture. Core sources,
ABI, manifests, nine-premise audit, cache authentication and guards are unchanged.
The larger scalar proof's resource fit is unmeasured. Local evidence is a
metadata-only typecheck against source-equivalent cached P4 crates, static/lint
checks and Python SQLite TEXT/default/NULL/rollback/reopen checks. This is not a
fresh Cargo engine or native proof result. All three public Cargo engine checks
and MySQL conditional native proof remain required. The existing SQLite native
Notes gate does not establish this Invoice Decimal fixture's coverage.

### P7 candidate: wall-clock Time only; true binary deferred

Binary is not currently portable raw BLOB support: Binary bindings encode the
PostgreSQL `\x` hex representation and reads expect that representation. The
shared byte bindings/assignment descriptor lose Binary versus Text provenance;
SQLite binds text and Connector/C uses MYSQL_TYPE_STRING. Prefix sniffing would
corrupt legitimate Text values. True BLOB support therefore needs explicit typed
bind/result metadata plus backend BLOB operations or typed projections and a
reviewed native contract. A hex TEXT fixture would not establish BLOB parity.

This increment instead adds a nullable wall-clock Time to the existing scalar
model. An application validator narrows the existing Time codec to midnight
through 23:59:59.999999, rejecting the codec's otherwise-valid 24:00:00 before I/O.
Negative durations and excess fractional digits are excluded. Constant default,
explicit NULL, midnight/max, one-microsecond edit, rollback and reopen use identical
typed application code. PostgreSQL/MySQL use TIME(6); the SQLite bootstrap explicitly declares TEXT
with the same quoted constant default, as checked separately.
There is no timezone, duration or general SQLite SQL time-arithmetic claim.

The same isolated scalar native consumer and truthful three-engine receipt scope
are reused. Core/ABI/manifests/nine premises/cache guards are unchanged. Local
metadata-only typechecking of the actual scalar fixture against unchanged cached
P4 sources passed, as did Python SQLite fixture DDL/text/default/NULL/microsecond/
rollback/reopen checks and static lint/stub checks. These are not fresh Cargo or
native proof results. Disk exhaustion prevented engine/build attempts. All three
public Cargo engines and MySQL conditional native scalar proof remain required;
SQLite Notes native acceptance does not cover this wall-clock fixture. Scalar
proof resource fit remains unmeasured.

### P8 integrated Binary provenance; no BLOB driver enabled

Existing/custom BindValue implementations default to Text. Binary and Param::Binary
retain raw bytes; PostgreSQL explicitly lowers to its unchanged legacy hex bytes.
Prefix-like Text remains Text. Columns retain declared format for nullable values;
model! generates result metadata. Hand-written Model implementations must declare
Binary through field_transport_kind and has_binary_fields. Public unbounded
Column constructors retain compatibility and use declared model metadata.

Writes retain owned typed assignments/equalities through descriptors/statements.
Predicates preserve provenance through composition, IN, cursors and cross-model
subqueries/correlations. Joins check projections/conditions; preloads check their
entire tree before parent I/O. SQLite/MySQL Binary inputs/results, including NULL
and empty, reject before I/O. Supported-only join projections remain usable.
Association keys remain sealed Id/Uuid. Builtin Binary is not a Copy cursor key;
the generic cursor test uses an explicit Binary-marked prefix and final Id.

Session::fetch now validates raw Param queries against its dialect. Query::fetch
retains its PostgreSQL legacy callback convention; other callback backends must
use fetch_with_dialect. Untyped byte APIs cannot recover already erased types.
Direct generated-write adapter entry points also check capability. No raw BLOB
operations, driver ABI, foreign premises or proof-policy changes are introduced.

Actual isolated Cargo compatibility tests cover provenance, NULL/empty/prefix Text,
PostgreSQL bytes, nested non-Binary outer queries, associations/joins/preloads and
cursor rejection. These are not real-engine BLOB or native theorem results. The
exact source manifest is audited; hash updates establish identity, not proof.
All normal native/package/CI gates remain required before publication.

Review corrections preserve compatibility and parameter accuracy: declaration
metadata follows ReadField (Text by default, Binary explicitly, CustomField via
BindValue), so decode-only field implementations need no new binding trait.
Edit replacement/restoration and oversized static NULL clears keep typed inputs
aligned with actual bindings; static Binary expressions retain a separate
capability flag. Direct two-stage association loads validate both queries before
link I/O. Internal path/preload preflight defaults conservatively allow only the
legacy PostgreSQL path when an implementation has no explicit capability check.

### Single-parent associations

The common `association_children` consumer uses the existing `Database::children`
API and a declared nullable-owner has-many association on PostgreSQL, SQLite and
MySQL. It checks an empty parent, multiple children, NULL child values, excluded
NULL-owner rows, a bound child scope and deterministic child-ID ordering. The
same read-only assertions run after reopening the database in another process.
MySQL needs its existing dialect renderer for this association path and bounded
placeholder-only IN lists; no SQL rewriting or raw query fallback is used.
PostgreSQL and SQLite keep their existing association fetch path.

The MySQL native gate proves a fourth independent consumer with its own source
closure and exact nine-premise verdict, then requires its exact-source receipt
alongside the three existing scenarios. This is not a combined-program proof.
The existing aggregate resource budget is unchanged; proof fit remains unmeasured.
SQLite's existing fresh package consumer exercises the same association source.
Local SQLite runtime and compiler results do not establish fresh PostgreSQL or
MySQL runtime or conditional proof success; those remain required hosted gates.

Remaining priorities: nested/per-parent preloads on MySQL, broader join
projections and aggregate semantics, then targeted upserts. Nested writes, bulk operations, migrations/savepoints and
streaming/pooling each require separate engine-specific acceptance. In particular,
MySQL ON DUPLICATE KEY is not a declared-target upsert: a different unique supplier
reference collision must fail without mutation, including after reopen.

### Batched children acceptance

`Database::children_many` already uses the bounded has-many IN path enabled by
the single-parent MySQL renderer correction. The common fixture now exercises
this existing API on all three engines: parent input order, empty groups, ordered
multiple children, nullable owner/value, scoped bindings, empty input, duplicate
parents and the combined filter-binding budget. Empty/duplicate/over-budget
checks also assert that the adapter callback is never invoked. The limit remains
a global child-page limit, not a per-parent limit; nested ranked preloads are
outside this slice. No shared implementation, ABI or premise change is needed.
The same source runs in independent process-reopen acceptance and exact receipts
require its batch coverage. Fresh PostgreSQL/MySQL runtime and native conditional
proof results remain hosted checks; unchanged aggregate budget fit is unmeasured.

### Bounded inner and left model joins

The `association_joins` app uses existing declared associations and public
`Select::inner_join` / `left_join` APIs. A bound ON scope is applied before a
bound root filter; results have deterministic root-ID/child-ID ordering. Matching
children with NULL values remain present, while an unmatched left parent has
`None`. NULL-owner and out-of-scope children do not leak into either result.
The fixture uses existing tables and repeats the reads after process reopen.

The native MySQL join app is a separate fifth source closure with the same nine
foreign premises, strict source-bound receipt and unchanged main aggregate budget.
It is not a proof of a combined five-scenario program. No Binary join capability,
aggregate/window semantics, nested join path or per-parent pagination guarantee
is added by this acceptance slice. Fresh PostgreSQL/MySQL runtime, conditional
proof success and aggregate budget fit require the exact hosted gates.

MySQL ordinary join reads admit at most two model slots; longer paths reject
before I/O. PostgreSQL/SQLite paths, joined pagination and grouped queries retain
their existing behavior. Ordinary ordering follows each backend's native NULL
placement and collation; this slice promises neither cross-engine collation nor
identical NULL sort placement. Explicit NULL-order modifiers remain unsupported
on MySQL and reject before I/O.

### Named conflict targets and the next bounded read slice

Named upsert parity is not delivered. `Conflict`/unique-key metadata retains the
explicit `(supplier, sku)` target for PostgreSQL/SQLite ON CONFLICT SQL. The plain
MySQL descriptor deliberately rejects any conflict policy before rendering or
connection I/O. A supplier-reference UNIQUE collision, e.g. existing
`(1, bolt, ref-A, 100)` and incoming `(1, washer, ref-A, 999)`, must error and leave
rows unchanged after reopen. Likewise an incoming target matching one row while
its replacement reference collides with a distinct row must not mutate either.
MySQL ON DUPLICATE KEY acts on any unique index and is not equivalent; a precheck
is race-prone. Supporting this contract needs a separately reviewed atomic
algorithm, physical key/collation validation and error/deadlock policy. The focused
descriptor regression preserves rejection for matching, wrong-target and
distinct-row-collision input shapes; it is not real-engine upsert acceptance.

Instead, the existing unranked single-level `Select::preload` now admits MySQL's
bounded IN path, already used by `children_many`. The common association app
checks parent order, empty/multiple child groups, scoped nullable children,
deterministic child order and an empty parent result after process reopen.
This is a parent SELECT followed by a child SELECT; Database calls do not promise
a single snapshot. A caller-provided Session keeps its existing transaction
semantics without adding an isolation guarantee. Child limits are global, not
per-parent. Ranked per-parent MySQL preloads still reject before child I/O,
after a legitimate parent read; no whole-plan zero-I/O claim is made.

Remaining priorities are ranked/recursive preload acceptance, broader join
projection/aggregate semantics, then targeted upserts and separately scoped bulk,
savepoint/migration and streaming work. Existing proof budgets remain unchanged.

### Ranked audit and two-level unranked preloads

Portable per-parent top-N is not delivered. The PostgreSQL ranked renderer emits
a nested SELECT with ROW_NUMBER/PARTITION BY, a quoted rank alias and PostgreSQL
placeholder logic. MySQL's native guard intentionally rejects multiple SELECTs
and function calls. A safe extension needs a structural dialect renderer, narrowly
validated window grammar and a combined scope/parent/rank binding budget, in
addition to the 64-row bound. Multiplying a global LIMIT by parent count would not
implement per-parent top-N and is not used.

Instead, the common app verifies existing unranked two-level preload composition:
Family -> Child -> Event. Two populated frontiers are independently repartitioned
into caller parent order, with bound scopes, deterministic unique-ID order,
nullable event values, an empty parent and excluded NULL-owner/out-of-frontier
rows. The same app runs after process reopen. No shared implementation or ABI
change is needed. Each level has a global page cap; Database executes separate
SELECTs and does not promise one snapshot. Existing caller Session semantics apply
without any new isolation guarantee. Ranked SQL, deeper limits and cross-engine
collation remain outside acceptance; hosted real PG/MySQL runtime, conditional
proof results and unchanged aggregate budget fit remain required.

### SQLite per-parent top-N

SQLite now executes the existing `preload_per_parent` API using the actual
ROW_NUMBER/PARTITION BY window query, bounded IN parent keys and numbered
placeholders. PostgreSQL retains its array-based ranked path unchanged. MySQL
ranked preloads remain explicitly unsupported; no guard or foreign premise changes
are made. The SQLite computed rank has no column affinity, so its positive bounded
PageLimit parameter is explicitly CAST to INTEGER. Binding text without that cast
would compare storage classes and incorrectly admit all ranks.

The app selects parents 9,8,4, each populated parent having more than N=1 visible
events tied on scope, with a non-null unique event-ID tie-break. Expected leaves
are 200 and100 respectively, plus an empty parent; a global LIMIT2 would instead
return100 and101 from only one parent. Scope exclusions, nullable fields and reopen
are checked. Duplicate/empty frontiers, combined filter/parent/rank parameter
budgets and the parent-count times N <=64 row bound are tested. Invalid frontiers
reject before child I/O, after the legitimate parent SELECT; no whole-plan zero-I/O
or cross-query snapshot claim is made. Database and Session keep existing
transaction semantics. Shared proof-input changes require the exact normal gates;
hosted PG/MySQL runtime, conditional proof success and aggregate fit remain pending.

### MySQL ranked per-parent top-N

MySQL now uses the same public `preload_per_parent` API for a single declared
partition key and the existing portable scalar predicate subset. A separate
structural renderer emits fixed derived ROW_NUMBER/PARTITION BY SQL, matching
inner/outer projections, validated backtick identifiers and bound values, with
`CAST(? AS UNSIGNED)` for the positive bounded PageLimit. PostgreSQL/SQLite
ranked rendering is retained unchanged.

Native admission uses a separate bounded generated-window grammar; ordinary
SELECT function/subquery restrictions remain unchanged. Projection, partition,
order and alias consistency and parameter caps are required. Unsupported shapes
reject before child I/O; no arbitrary SQL rewrite, global LIMIT approximation,
new foreign premise or resource allowance is added. The existing two populated
parents/ties/unique-ID/scope/NULL/empty/reopen fixture now expects real top-one
results on MySQL too. The sum of scope/parent bindings plus rank is at most16,
and parent count times N remains at most64. Database multi-query reads do not
promise one snapshot; caller Session semantics are unchanged. Fresh MySQL runtime
and conditional proof/budget fit remain exact hosted acceptance requirements.
Earlier sections describe the prior unsupported state; this slice supersedes
that MySQL-ranked limitation only for the admitted bounded shape.

### Generic nested atomic create

`NestedDraft::save` is already generic over Database/WriteSession. This slice adds
real application acceptance, not a new nested-write API. The common HasMany::nested,
cast! and save fixture creates a generated-key parent and two generated-key children
in one transaction. A duplicate second child must roll back the parent and first
child. Invalid cast input performs no write; attempting to replace the protected
owner fails and rolls back earlier writes. Public SELECTs and separate-process
reopen verify the surviving rows and ownership. Identity gaps/reuse are not part
of the guarantee. The accepted schema is stable and trigger-free, with actual
generated primary keys, the owner foreign key and UNIQUE(board,title). Schema
bootstrap occurs outside the DML transaction.

Existing-child updates now admit exactly two canonical positive Id equalities on
MySQL: identity followed by an unassigned owner column. Both predicates remain in
the locked match and UPDATE. The common application updates an owned child, matches
a no-op child and inserts another atomically; later duplicate, missing-child and
moved-owner failures roll back parent and earlier children. Missing/moved snapshots
produce ChildMismatch, not optimistic-version conflicts. The test's independent
id-only peer mutation does not permit nested reparenting. Stable trigger-free
schemas are required; concurrent DDL is outside this slice. Unlink,
additional/composite owner scopes beyond the exact scoped-version case below, bulk, default MySQL savepoints and
named-target MySQL upserts remain separate gaps.

| Nested operation | Current evidence/status |
| --- | --- |
| Atomic create, owned update/no-op plus new child | SQLite Cargo and native create/reopen verified; PG/MySQL new application runtime pending |
| MySQL id + owner structural update | Implemented, unit-tested and pinned-native compiled; real-engine and formal verdict pending |
| Scoped Delete with exactly id + owner | Implemented; SQLite runtime verified; MySQL runtime/formal pending |
| More than one owner scope | Unsupported by this MySQL admission |
| One owner + declared version on UPDATE | Implemented candidate; actual SQLite verified, MySQL/formal pending |
| Named-target MySQL upsert | Nonportable through ON DUPLICATE KEY; remains fail closed |

Independent native consumers reuse exactly the common source with
nine MySQL or ten SQLite premises; separate verdicts are not a combined-program
proof. Existing authenticated cache, hard aggregate budgets and old consumers
remain required. Fresh PG/MySQL runtime, conditional proofs and budget fit remain
hosted requirements; local SQLite evidence does not establish them.

### Scoped owned deletion and bulk boundary

MySQL now accepts ordinary Delete with exactly canonical positive id and owner
bindings. Both conditions remain in the locking pre-read and DELETE; missing or
wrong-owner matches perform no mutation. The returned model is the locked before-row,
not an affected-count guess. Stable trigger-free schemas are required. Nested
allow_delete uses this existing API; a later duplicate child rolls back the parent
and earlier deletion. The fixture also checks positive removal and reopen.

BulkSession/ReturningSession remain separate gaps: their genuine bounded multi-row
statements, returned rows and conflict semantics cannot be replaced by per-row
loops. MySQL lacks multi-row RETURNING and batch statements currently lack the
necessary neutral structural plan. This slice does not enable bulk or emulate it.

### MySQL savepoint sessions (provisional)

The existing SavepointSession API now has a bounded MySQL implementation on the
same owned connection. Accepted writes target transactional InnoDB tables under a
stable schema; nontransactional tables and DDL implicit commits are outside scope.
Marks are generated numeric names; user SQL is not accepted.
Duplicate failure is recoverable only after actual ROLLBACK TO and RELEASE both
acknowledge the original mark on the same non-reconnecting active connection.
Inactive, lost, ambiguous or failed cleanup poisons the outer transaction. A caught
write error followed by callback success cannot restore a committable MySQL session.
Panic/incomplete nested cleanup has sticky taint; outer callbacks cannot clear it.
Callback replacement and consuming commit/rollback during a scope are rejected.

This adds one explicit bounded native savepoint-control assumption; the old nine
contracts retain their meanings. The savepoint feature is opt-in. Cargo selects `features=["savepoints"]`;
native consumers replace the ordinary dependency with
`//experiments/mysql/native/savepoints:pack_mysql_native`. The public Mysql type
and SavepointSession API keep the same names. Do not link both native variants in
one consumer. The default build cfg-excludes the foreign module and capability and retains the
post-P22 boolean poison state. Rc ownership and scope state exist only in the opt-in build.
Independent object audits verified eight default ordinary roots retain their old
nine C imports, the default mixed typed consumer retains its old twelve C symbols,
and the opt-in nested root adds only mn_savepoint. Raw imports are not qualified
conditional verdicts: actual ten/old-nine/old-twenty-one verdict audits and Bazel
analysis remain required. C status tests and
native body compilation are not proof of engine semantics. Fresh MySQL recovery,
connection-loss/automatic-end behavior, conditional verdict and unchanged aggregate
budget fit remain required hosted acceptance. MySQL migrations remain unsupported:
DDL implicit commits cannot satisfy MigrationSession atomic installation.

The earlier unsliced-premise propagation blocker was resolved by feature
isolation, not by broadening ordinary allowlists. The durable recovery fixture
commits a later write, verifies it through a fresh adapter connection and only then
removes it in a separate cleanup transaction. Duplicate, nested outer rollback and
caught-error negatives remain. New MySQL runtime and complete conditional verdict
acceptance remain pending; no migration capability is enabled.

### Independent savepoint acceptance root

Savepoint acceptance now uses only `savepoint_recovery.rs` and its own
`portable_savepoint_rows` table. The original nested application source and every
assertion are unchanged modulo whitespace from post-P22; its MySQL consumer again
uses the default nine-premise library. The new MySQL savepoint consumer selects
the opt-in library and exact ten-premise policy; the independent SQLite consumer
also retains its exact ten premises. Each root requires its own authenticated
cache, reachable source/proof graph, conditional build, create/reopen execution
and strict source-bound receipt. No combined-program theorem is claimed.

The small fixture commits a durable later write after duplicate recovery, verifies
it on a fresh adapter read, rolls back nested released work with its outer mark,
and retains caught-error negatives. Physical reopen requires exactly seed1 and
durable3. The MySQL connection-loss/auto-end/no-reconnect C probe remains mandatory
before its savepoint receipt. Existing aggregate deadlines, workers, memory and
swap limits are unchanged; proof fit and new MySQL runtime remain unmeasured until
the normal hosted gates run.

### Owned optimistic update

Named-target MySQL upsert remains unsupported. Savepoint recovery identifies no
UNIQUE constraint, and generic execute failures cannot safely be treated as SKU
conflicts; ON DUPLICATE KEY and precheck-then-update are not substitutes.

The narrower implemented candidate accepts exactly id, an unassigned owner and
the declared lock-version equality on UPDATE. All three remain in the locked match
and mutation; the version is located by metadata rather than filter order. The
existing current locking classification retains owner scope: stale matching-owner
is Conflict, while wrong owner or missing identity is Missing. MAX overflow and
later history failure still roll back. Extra scopes and owner mutation remain unsupported. Scoped versioned Delete is
described separately below. Stable transactional trigger-free schemas
are required. No foreign boundary or shared model proof source changes.

A separate owned application uses disjoint tables and an id7
case: owned edit, no-op version increment, stale/wrong-owner/missing rejection,
checked MAX and later duplicate-history rollback. Reopen verifies owner9, payload71,
version3, while every old ticket/history assertion remains. Cargo SQLite runtime
and local compiler checks are distinct from pending MySQL/PG runtime and formal
native acceptance. No shared-core or foreign-premise change or per-row upsert emulation is introduced.

### Owned optimistic proof-root separation

The original ticket_edits helper, old three-column table and every race/runtime
assertion are restored exactly to the verified pre-feature source. The owned model
and all new cases live only in owned_optimistic.rs, using portable_owned_edits and
portable_owned_history. Its duplicate id101 targets a valid pre-seeded history row
whose FK refers to its own ticket7, so late failure proves rollback of an earlier
versioned mutation. Its own MAX42 row is independent of the original history data.

The dedicated fixed owned job uses the same nine premises, 12 GiB memory, 16 GiB
swap, 3900-second service and 85-minute job limits. Its source graph must include
only the owned helper; aggregate receipts require it exactly once alongside all
original scenarios. No proof composition or measured theorem-memory fit is claimed.
Portable PG/SQLite/MySQL runtime coverage still invokes both independent helpers.

### Compare-only owned version DELETE

`Delete::expect_version` now exports the builder-validated declared lock column
separately from UPDATE's increment metadata. MySQL admits exactly caller id, one
unassigned canonical Id owner, and that declared version, in either filter order.
The current locking match and DELETE retain all three predicates. The locked
returned row keeps its original version; MAX is valid because deletion performs
no arithmetic. A stale visible owner is Conflict; a wrong owner or missing row is
Missing through the existing owner-scoped current-read classification. Other
guards, arbitrary additional scope and unowned versioned DELETE remain rejected.

The independent `owned_version_delete.rs` fixture has disjoint tables. It checks
both predicate orders, successful compare-only deletion, MAX, stale/wrong-owner/
missing outcomes, and rollback of an earlier update plus deletion when a later
insert collides. Separate-process and physical reopen require only record
`(7,9,70,1)` and audit `(101,5)`. Cargo and native SQLite passed locally; PostgreSQL
and MySQL engine execution, configured Bazel analysis and full conditional
verdicts remain required hosted checks. This is an ordinary generic WriteSession
operation, not an addition to the Binary TypedSqlite/TypedMysql wrapper API.

The dedicated fixed `version_delete` MySQL shard uses the existing nine-premise
consumer policy and unchanged 12/16 GiB, 3900-second, 85-minute limits. SQLite
requires its separate ten-premise consumer receipt alongside existing independent
roots. Neither theorem fit nor a combined proof is claimed. Only the descriptor
source digest changes in the reviewed 107-input shared model closure; no foreign
contract or old owned-update/history fixture changes.

### SQLite plain multi-row count-only INSERT

The existing `Database::insert_all`/`BulkSession::insert_all` API now has a SQLite
plain homogeneous INSERT subset. Builder-owned structural chunk metadata supplies
table, ordered columns and row count; adapters render one multi-row statement per
16-binding chunk. No PostgreSQL SQL is parsed or rewritten, and there is no
per-row substitute. Empty input performs no IO. All chunk shapes and Text/NULL
transport bindings are validated before the automatic transaction begins;
DEFAULT VALUES, conflict/upsert, source inserts, Binary, UPDATE-all and DELETE-all
remain unsupported in this adapter slice. PostgreSQL's existing branch is unchanged;
MySQL BulkSession remains unsupported and its changed-row behavior is not altered.

SQLite captures its direct changes counter at the same successful DONE event,
before finalization or another statement. The counter is checked and summed with
overflow detection, never inferred from input length; trigger side effects are
not counted. Operation errors poison the transaction and roll back earlier chunks.
The common fixture inserts 17 rows in chunks 5/5/5/2 with NULLs, then proves middle
and last chunk duplicate failures preserve exactly those 17 rows after a separate
process and physical reopen. Actual Cargo/native SQLite runtime passed locally.

Native bulk is opt-in at `//native/sqlite/bulk:pack_sqlite` with the same public
Sqlite type/API; use it instead of linking both variants. The new named
`pack_sqlite::adapter::bulk_boundary::ps_changes` assumption bounds a captured
statement counter/lifetime, not general SQL semantics. Default native imports
exclude it. The declared bulk consumer policy is the original ten contracts plus
this one; full qualified conditional verdict/Bazel analysis and hosted job fit
remain pending. The small local conditional theorem establishes only the counter
bound, not SQL or transaction correctness. A fixed parallel bulk job retains the
12/16 GiB, 3900-second and 85-minute bounds and aggregates with all existing typed
package receipts. No multi-row RETURNING or named-target upsert parity is claimed.

### MySQL plain multi-row count-only INSERT

The same `Database::insert_all`/`BulkSession::insert_all` plain homogeneous API
now has an experimental MySQL implementation. Each chunk is one structural
backtick/placeholder multi-row INSERT, not a loop over records or SQL rewriting.
Whole-batch preflight requires the public schema, explicit canonical non-NULL Id
for every row, at most 16 bindings per chunk, bounded Text/NULL transport and
8192-byte generated SQL. DEFAULT VALUES, conflicts/upserts, source inserts, Binary,
UPDATE-all and DELETE-all remain rejected before bulk SQL execution. Empty input
opens no transaction. Inside the live transaction, a safely quoted zero-row prepared SELECT first
acquires the target table's transaction-duration metadata lock. Only then are
InnoDB and zero triggers checked, followed by active-transaction checks before
mutation and after execution. External DDL must wait until transaction end; no
global lock is used. These checks necessarily perform IO. This adapter uses its
fixed localhost root/public test connection. A different credential model needs
SELECT and complete trigger/engine catalog visibility; restricted metadata
visibility is not an established supported configuration.

Cargo reads `mysql_stmt_affected_rows` from the same successful owned statement
before finalization. Native bulk uses a separate combined execute/count operation
under its registry mutex; failed, error-sentinel or over-16 counts fail closed and
poison the transaction. Counts are checked against chunk size and summed with
checked overflow, never inferred from input length. CLIENT flags, ordinary UPDATE
changed/matched behavior and generated-key metadata paths are unchanged.

The existing 17-row NULL fixture runs in all three portable engine lanes, with
four chunks and middle/final duplicate failures followed by independent reopen.
A new fixed MySQL bulk shard loads only that helper. Native support is opt-in via
`//experiments/mysql/native/bulk:pack_mysql_native` (same Mysql API; do not link both
variants). Its declared conditional policy is old nine contracts plus
`pack_mysql_native::adapter::bulk_boundary::mn_execute_count` and
`pack_mysql_native::adapter::bulk_boundary::mn_tx_active`; default imports remain
old nine. The latter explicitly exposes the existing no-reconnect DO-0-refreshed
transaction state operation rather than silently extending old contracts. The bounded counter theorem proves only its foreign result bound.
Local Cargo compilation/no-IO tests, native compilation, C tests and SQLite runtime
passed; actual MySQL bulk engine execution, configured Bazel/full qualified
verdict and shard timing remain pending normal hosted acceptance.

The exact MySQL bulk branch also requires all three independent SQLite jobs and
their five strict receipts. Existing MySQL shards remain, with unchanged resource
caps and source/cache/graph checks. No multi-row RETURNING, arbitrary bulk mutation
or named-target upsert equivalence is claimed.

The hosted bulk shard must run a real two-connection prepared-SELECT MDL probe:
concurrent ALTER times out while the transaction remains active, succeeds after
rollback, and SHOW CREATE verifies restoration. It must reject a real MyISAM target
and an InnoDB target with a BEFORE INSERT trigger writing to a MyISAM side table,
with exact Unsupported errors and zero physical mutations. Only after cleanup
may the positive 17-row fixture and reopened physical checks produce the strict
receipt. New engine probes and the full eleven-premise verdict remain pending
hosted execution. The count unit test includes the actual production client helper
with only Connector I/O stubbed.
