# Reproducing the checks

The code targets [anthropics/rattle at 3237c1496](https://github.com/anthropics/rattle/tree/3237c1496bb7566637d2bacf51c67d8c984d4e56).

## Functional coverage

Core leaf packages call functions with AnTT postconditions in its own Rattle module. The database entry point composes the model and wire libraries. These statements quantify over inputs satisfying the functions' preconditions. The `#[total]` functions also prove termination without panic under those conditions assuming no thread is starved. Operations that may grow a vector specify their result on normal return.

| Package and source | Functional contract | Behavior checked by examples and tests |
| --- | --- | --- |
| [pack_config](../crates/config/src/verified.rt) | The access predicate specifies that the requested mode must match the declared secret flag. | File and environment resolution, startup validation and redacted formatting. No end-to-end secrecy proof. |
| [pack_check](../crates/check/src/verified.rt) | Longest equal prefix, exact seeded case and replay for bytes, printable ASCII, unsigned and signed integers. Search returns the first failing case or every case passed. The original and reduced value fail. Attempts stay within budget. Signed conversion has a checked inverse. | Public report construction, capture of the diagnostic, concrete user predicates and compatibility with saved vectors |
| [pack_iotest](../crates/iotest/src/verified.rt) | Exact prefix transfer and remaining bytes. The schedule cursor starts empty and advances by the exact length-major lexicographic successor or exhausts. Replay returns the mapped sequence or rejects an invalid ID. Minimization preserves failure by deletions and rules out each further single deletion. | Script consumption, handling zero progress, recovery after errors, composition with standard I/O helpers |
| [pack_frame](../crates/frame/src/verified.rt) | Exact length-prefixed encoding. The public decoder loop implements a byte-by-byte specification including output, state, rejection and EOF. Arbitrary finite chunk partitions have the same final state, messages and EOF result as concatenation. | Concrete round trips, transport delivery, interaction with scripted failures |
| [pack_http](../crates/http/src/verified.rt) | Bounded head scanning, byte conservation, split laws for head and body, consumption, decimal limits, sticky rejection and EOF. The public parser binds the decision to the [request grammar](../crates/http/specs/GrammarHead.antt) on the exact collected bytes. | Malformed request corpus, response encoding, pipelining and independent reference comparison |
| [pack_model](../crates/db/model/src/verified.rt) | Canonical positive decimal IDs up to the signed 64-bit maximum, exact text classification and accepted bytes, column access with missing and null results, page limits, row counts, identifiers, placeholder encoding, binding capacity, key lookup and the forward migration count | Typed adapter calls, SQL placeholder order, field errors, model decoding and changesets |
| [pack_pg_wire](../crates/db/pg_wire/src/verified.rt) | Bounded message length, exact counted parameter bytes and SQL NULL in Bind and exact one-byte ReadyForQuery state | Protocol transcript tests, row order, error recovery, transaction outcomes and real persistence |

Outbound response framing and pack_http_client transport/policy have runtime split,
bounds and loopback checks. They reuse the verified head scanner/field/decimal helpers,
but have no new complete-response or network functional postconditions. Native verdicts
are kept distinct from those runtime observations; existing request proofs are unchanged.

### HTTP and storage boundaries

[The HTTP specification](../crates/http/specs/Lib.antt) scans up to the first complete head or its inclusive cap. The scanner preserves the head and unconsumed suffix across a split. The body law separates the consumed prefix from any following request. The [production head parser](../crates/http/src/syntax.rt) uses the [request-line, host and length checks](../crates/http/src/grammar_atoms.rt). The public push contract requires the decision specified for the collected head and body limit. It covers method and target, percent escapes, version, retained ordered OWS-trimmed header names and values, required Host and port, Connection tokens, length, unsupported fields and rejection order. The specification models the [documented subset](../crates/http#request-syntax). Response serialization, socket behavior, resource exhaustion and full RFC conformance remain outside this guarantee.

[Notes](../scripts/notes) checks a leap-day creation time in a Kathmandu session before and after edits. [Dispatch](../scripts/dispatch) compares a Newfoundland session's history with a separate UTC SQL projection. It upgrades a legacy event, verifies the unknown time in JSON and binary frames and removes the clock default to check rollback. These are runtime checks of [timestamp handling](database.md#utc-timestamps).

[Dispatch](../examples/dispatch) tests those layers together. Its [search checks](../examples/dispatch/acceptance.py) cover literal wildcards, pagination, joined project names and both branches of a grouped focus filter in each project. [Independent SQL](../scripts/dispatch) checks the matching IDs after reopening a ticket. The [books example](../crates/db/examples/migrations.rs) checks case-sensitive LIKE and negation on nullable authors. These are runtime checks. A PostgreSQL permission change on the disposable cluster forces the activity insert to fail after the ticket update. Fresh reads and an independent SQL query check consistency. The statement, transaction protocol and database engine are outside the functional proof. The adapter reports an uncertain commit separately and the app never retries it.

[Association filters](database.md#association-filters) are exercised by SQL and HTTP tests. `scripts/showcase notes` checks a note without history and one ID for eleven edits. `scripts/showcase dispatch` checks a reopened ticket, 11 projects with two matching tickets each across two pages, and independent SQL counts. [Predicate tests](../crates/db/src/join_tests.rs) check parameter order, join aliases, self references and budgets. These tests do not establish a formal proof of PostgreSQL execution.

The parent lookup proof covers integer IDs. UUID grouping compares all 16 bytes at runtime. The [association tests](../crates/db/src/association_tests.rs) and [migration example](../crates/db/examples/migrations.rs) check UUID joins, preloads and owner-scoped writes. [Independent SQL](../scripts/test-migrations) checks generated keys and constraints. [Notes](../scripts/notes) and [Dispatch](../scripts/dispatch) exercise public IDs on existing rows, repeated upgrades and new writes.

Run `scripts/showcase fields` to store a [parcel](../crates/db/examples/fields.rs) with a native PostgreSQL enum, a signed code and a custom room number. An additional label in the fixture simulates a newer writer. The consumer rejects an unknown stored value and rolls back a write whose default it cannot decode. [Independent SQL](../scripts/test-fields) checks the complete surviving set, text escaping, a route grid with nonstandard lower bounds and the full JSONB document after rollback. [JSONB tests](../crates/db/src/jsonb_tests.rs) cover nullable fields, exact numbers, key and path bindings, malformed data and size limits. The [embedded record checks](../crates/db/src/embed_tests.rs) exercise indexed validation errors, document equality and virtual fields. The native route example reads the typed insert through the raw JSONB projection, clears the document and rolls back the draft. Two sessions then edit one delivery. The stale removal matches zero rows and SQL verifies the committed stop order and metadata. The [projection tests](../crates/db/src/projection_tests.rs) also exercise the difference between external input and database text. These are runtime checks.

The [book cover migration](../crates/db/examples/migrations.rs) distinguishes a missing thumbnail from an empty one and round-trips the largest supported payload. [Independent SQL](../scripts/test-migrations) compares all 4,095 bytes and rejects a larger direct write. These runtime checks use the existing verified text parameter framing. The hex codec is outside that proof.

The [inventory example](../crates/db/examples/bulk.rs) exercises generated defaults, read-only fields and automatic timestamps. A deliberately backdated fixture distinguishes equal-value replays from actual changes. [Independent SQL](../scripts/test-bulk) checks the surviving state after rollback. These are runtime checks. Field policies govern typed writes through the declaring model. PostgreSQL grants and constraints apply independently.

### Search and decoder assumptions

The [search contracts](../crates/check/specs/Check.antt) describe the callback through its postcondition. To interpret a reported pass or failure as a property of the input, supply a deterministic, terminating callback whose contract describes that property. A weak callback specification gives a weak guarantee. The [schedule minimizer](../crates/iotest/src/verified.rt) requires a stable predicate across reachable callback states. The schedule predicate returns true for a failure. The property checker returns false for a failure.

When byte or printable text shrinking finishes with attempts left, each single deletion and each smaller value at one position passes. Integer shrinking with budget left reaches the target or has a passing immediate neighbor toward it. These are local guarantees. A budget cutoff can leave more reductions available. No result establishes a global minimum or correctness of an arbitrary property outside the generated cases.

The [decoder specification](../crates/frame/specs/Lib.antt) defines a separate step and scan, the append law and the partition theorem. [Loop invariants](../crates/frame/proofs/Invariants.antt) connect that scan to the actual unread suffix. Rejection is absorbing. The theorem covers partitioning a fixed byte stream. Whether the sender delivered those bytes is outside its scope.

No package adds axioms. The [accounting example](../contracts/src/main.rt) remains a small tutorial. The [stream lab](../examples/stream-lab) and [database service](../examples/notes) are regression checks, including 115,200 repaired cases and a real PostgreSQL round trip. Runtime assertions may still panic.

## Rattle on Linux

Use x86-64 Linux with AVX2, Bash, Python 3.8+, curl, tar and a SHA-256 utility. The [download script](../scripts/fetch-rattle) gets the community rattleup distribution for [Rattle 3237c1496](https://github.com/anthropics/rattle/commit/3237c1496bb7566637d2bacf51c67d8c984d4e56) from one pinned layer of [rattle-docker](https://github.com/nwnuyhs/rattle-docker). It checks the layer before extraction and verifies the compiler and library evidence separately. It never runs the community image.

If you trust this distribution, run the following from the checkout.

```sh
(
set -eu
tools=$(mktemp -d)
trap 'rm -rf -- "$tools"' EXIT
scripts/fetch-rattle "$tools/rattle"
export PATH="$tools/rattle/bin:$PATH"
scripts/rattle
)
```

For repeated runs, use `scripts/fetch-rattle /path/to/new-directory` once, then set `RATTLE_TOOLS` to that directory when running `scripts/showcase`.

The [workflow](../.github/workflows/check.yml) runs the examples and negative controls in a network-disabled build container, then checks the database service on private loopback. The Bazel jobs run on disposable GitHub-hosted Linux VMs with network access for dependency resolution. They use read-only repository permissions and disable credential persistence. Only trusted revisions should run these jobs. Use only trusted code in an isolated environment. Never share writable proof caches with other users. Read the upstream [threat model](https://github.com/anthropics/rattle/blob/main/rattle/docs/THREAT_MODEL.md).

`scripts/rattle examples` runs the in-memory library examples. `scripts/rattle demo` runs the combined one. Each builds a fresh single-crate program in a temporary directory, copying the relevant library sources as sibling modules. The [staging script](../scripts/stage) qualifies each package’s proof names and specification imports for that layout. Bazel uses each original crate's proof files directly. `rattle-run --proved` is required. The script never falls back to unproved compilation.

GitHub splits `scripts/showcase ci` into independent jobs. Run `scripts/showcase ci-core` for the smaller examples, replay and all negative controls. The three large linked examples run as `ci-models`, `ci-typed_query` and `ci-associations`. Use `ci-proofs` to run all four together. For live PostgreSQL use `scripts/showcase ci-notes` (including parameter and transaction), `scripts/showcase dispatch`, or a single example such as `scripts/showcase locks`. The groups `ci-schema`, `ci-writes` and `ci-sessions` remain available locally.

Database examples use a pinned PostgreSQL 16 image by default. To run the same checks on PostgreSQL 17, set `PACK_POSTGRES_VERSION=17` for the command. For example, `PACK_POSTGRES_VERSION=17 scripts/showcase nested` exercises association writes. Use `PACK_POSTGRES_VERSION=17 scripts/showcase ci` for the full showcase. The setting also applies to direct runs of `scripts/notes`, `scripts/dispatch` and `scripts/stock-service`. Both [images](../scripts/postgres-image) run on private loopback with disposable data. This setting has no effect on a deployed application or the separate local proxy test.

Run `scripts/showcase ci` with [Docker prerequisites](../README.md#see-it-work) to include the parameter example, Notes and Dispatch against disposable PostgreSQL. With a compiler already on PATH, `scripts/rattle server /tmp/notes` builds just the service and `scripts/notes /tmp/notes` tests it using Docker. The equivalent commands for Dispatch are `scripts/rattle dispatch /tmp/dispatch` and `scripts/dispatch /tmp/dispatch`.

Run `scripts/showcase notes` to check [named transaction steps](database.md#named-transaction-steps). The [transaction example](../crates/db/examples/transaction.rs) inserts a note and revision, attempts the same revision again and checks the failed step and database constraint. [Independent SQL](../scripts/notes) checks both upgraded histories and the new committed note and revision after a simulated indexing failure. The Notes and Dispatch harnesses also deny history inserts and check that the parent update rolls back. [Driver tests](../crates/db/src/plan_tests.rs) cover offline composition, validation, order, failure attribution, failed rollback and uncertain commit. These are runtime checks.

Run `scripts/showcase locks` to test [row locks](database.md#row-locks) across PostgreSQL sessions. The queue checks all 16 pairs of lock strengths, recovers from a timeout, skips an unavailable row and observes an actual blocked worker before releasing the lock. [Independent SQL](../scripts/test-locks) verifies both assignments and the untouched neighboring queue.

[Callback tests](../crates/db/src/callback_tests.rs) check ordering, transfer on release, parent cancellation, failed cleanup, rollback errors and uncertain commits. The [wire fixture](../crates/db/pg_wire/src/transaction.rs) distinguishes a rejected commit from a missing acknowledgement. The [Notes example](../crates/db/examples/transaction.rs) checks that a released callback can read the committed note on a second connection and that later callbacks run after an error.

Run `scripts/showcase isolation` to test [transaction isolation](database.md#transaction-isolation) with overlapping PostgreSQL sessions. It checks the server-reported level, snapshot visibility, a stale update and a serialization failure at commit that invokes only the rollback callback. [Independent SQL](../scripts/test-isolation) checks both roster rows.

The [conditional bid example](database.md#conditional-bids) exercises a case-insensitive SKU within a supplier, stale and equal proposals, both lookup orders, changes to and from NULL and a duplicate across statement boundaries. [Independent SQL](../scripts/test-upserts) checks the original spelling, winning price and version, archived bid and second supplier.

Run `scripts/showcase upserts` to verify [targeted replacements](database.md#upserts) for a composite partial unique index. The example tests broader index inference, duplicate proposals and transaction rollback. For [find or create](database.md#find-or-create), it waits for PostgreSQL to report a blocked writer before committing or rolling back the first writer. [Independent SQL](../scripts/test-upserts) checks both winners, the three earlier active prices and the unchanged archive. [Versioned quotes](database.md#accepting-only-newer-versions) also test a blocked stale writer, equal versions and mixed batches. Independent SQL verifies both new prices, source references and versions. The same example checks [typed projections and calculations](database.md#projections-and-aggregates), sums two maximum bigint prices inside a rolled-back transaction and verifies an empty result afterward. Independent SQL compares page and full-scope aggregates.

[Grouped joins](database.md#grouping-joined-rows) have runtime checks for qualified columns, ON and WHERE filters, HAVING, aggregate ordering and the shared parameter budget. [Notes](../scripts/notes) compares revision counts and latest versions with a child-only SQL query, including a history longer than the page limit. [Dispatch](../scripts/dispatch) checks twelve projects over two pages, a project with no qualifying tickets and a failed move followed by recovery. SQL independently checks the final workload.

The [supplier reports](database.md#grouped-reports) rank suppliers after filtering groups, compare counts for NULL keys and verify tied totals in a rolled-back transaction. The independent check uses a window function to rank active quotes and compare the winning rows with [DISTINCT ON](database.md#distinct-values-and-first-matches). The [projection tests](../crates/db/src/projection_tests.rs) also cover invalid ordering, result widths, typed decoding and binding budgets.

Run `scripts/showcase bulk` to test [multi-statement inventory imports](database.md#bulk-writes), affected counts, conflict skips, rollback and version-scoped operations above the read cap. A ten-row page counts as ten while the same filters count 71 across all pages. The [batch audit](database.md#keyset-pages-and-batch-reads) checks a stable snapshot during a concurrent insert, resumes a descending scan and compares every ID. The [composite scan](database.md#composite-cursors-and-worker-ranges) compares a stateless page, an explicit restart and two adjacent ranges with one independent PostgreSQL ordering over both depots. The transaction sees zero matches after a deletion, and a second connection still sees 71. The same example checks [bounded returned records](database.md#returning-bulk-records) and rolls back a later decoding failure. [Independent SQL](../scripts/test-bulk) checks the remaining depot. The command tag parser and batch renderer have runtime tests.

Run `scripts/showcase nested` for [nested changesets](database.md#nested-changesets). The [playlist example](../crates/db/examples/nested.rs) edits a loaded track, inserts another and keeps an omitted one. An additional queue keeps one track, unlinks another and deletes the third. A duplicate title aborts a save. Moving a track between cast and save blocks an update, a deletion and an unlink. Both failed removal attempts must roll back the preceding unlink, delete and rename. [Independent SQL](../scripts/test-nested) checks all three playlist names and each remaining track, including the NULL owner. The [set list migration](database.md#adding-a-foreign-key-to-existing-rows) protects new posters before validating historical links. It checks that a rejected validation leaves its version pending and a deferred song move fails at commit. A second session checks both unassigned posters, the validated constraint and the original song locations. [Facade tests](../crates/db/src/nested_tests.rs) cover validation order, ownership, limits, statement scope and returned identities. These are runtime checks.

Run `scripts/showcase lending` to check [relationships](database.md#one-to-one-and-optional-relationships) on private PostgreSQL. The example exercises both join directions and a deletion before commit. A separate SQL client checks the surviving members, card, loans and pins.

- [Card writes](database.md#writing-through-a-has-one-association) check duplicate issuance, missing parents and stale activation and deletion requests after a replacement. Rollback restores the original card number and activation flag.
- [Many-to-many writes](database.md#many-to-many-writes) pin a shared book for one reader, retry the add and remove the other reader’s link. A [nested preload](database.md#nested-preloads) checks a reverse traversal after an uncommitted removal and again after rollback.
- [Set replacement](database.md#replacing-a-reading-list) preserves a pin across a repeat and a failed foreign key. The server confirms a second writer blocks on an initially empty list. After the first commit, the waiter removes the newly committed link. Another transaction clears 65 entries across two pages and rolls back.
- Full-page fixtures count SELECTs at the session boundary. Each of three paths takes three SELECTs for 64 roots. The paths load members with loans and reading-list entries, [books with borrowers and cards](database.md#loading-a-borrower-and-card), and [members with both cards and loans](database.md#loading-sibling-associations).
- A deliberately incorrect one-to-one declaration detects a duplicate that would be row 65 in ID order. A separate GROUP BY confirms the duplicate. A [per-parent limit](database.md#per-parent-limits) gives three readers zero, one and two matching books in two SELECTs. A LEFT JOIN LATERAL query checks every ID and a tie at the cutoff. Both fixtures roll back.

[Multiple joins](database.md#joining-multiple-associations) have runtime tests for four bindings, repeated aliases, shared limits, nullable matches and orphan rejection. [Notes](../scripts/test-server.py) compares revisions 1 and 12 while only the last ten are on the history page. [Dispatch](../examples/dispatch/acceptance.py) reads an old event after reopening a ticket, rejects access through another project and checks that a rolled-back event stays missing. [Independent SQL](../scripts/dispatch) confirms the historical and current statuses.

[Join tests](../crates/db/src/join_tests.rs) check aliases, predicate placement, binding order, row bounds and malformed results. [Adapter tests](../crates/db/src/association_tests.rs) check query counts, duplicate detection, key validation and result order. [Notes](../scripts/notes) checks that a missing note and an empty history produce distinct HTTP responses. It restricts parent reads to the ID and verifies that the current body fails to load while revision history succeeds. [Dispatch](../scripts/dispatch) reads 13 events across two pages through both JSON and framed export, checks the exhausted cursor and verifies the row count in SQL. These are runtime checks.

Run `scripts/showcase constraints` to exercise [field error mapping](database.md#casting-and-database-errors) against real PostgreSQL. It exercises [savepoint recovery](database.md#savepoints), nested cancellation, outer rollback and a swallowed statement error. [Independent SQL](../scripts/test-constraints) checks the complete surviving booking set. It also reads the [room schedule](database.md#calendar-dates-and-local-times) in Asia/Kathmandu after writing it in America/St_Johns and rejecting an invalid closing time. A [range query](database.md#postgresql-ranges) matches one studio reservation at the handoff. The [deferred constraints](database.md#named-checks-unique-keys-and-exclusions) then reject a duplicate slot and an overlapping reservation at commit. A stale second reservation cancels a swap. Independent SQL checks both IDs and intervals after a successful swap. These are runtime checks.

The [migration contract](../crates/db/model/src/verified.rt) checks the number of pending steps for a forward target and refusal of backward or out-of-range targets. Rust tests cover model expansion, projection order, association declarations, bound writes, schema validation and SQL rendering. The Notes and Dispatch showcases check the installed SQL against the original files. Optimistic locking, manifest identity, locks, SQL execution, version history and rollback are tested at runtime. Run `scripts/showcase migrations` for a native consumer against disposable PostgreSQL.

## Negative proof test

```sh
scripts/rattle contract
```

Each control starts from a clean, proved program. The script edits one line at a time in a scratch copy and requires the compiler to identify the corresponding failed obligation.

| Changed code | Required failure |
| --- | --- |
| Stop comparison at offset zero | Maximality of the common prefix |
| Report exhaustion at the first failure | Every earlier case passed |
| End byte shrinking before checking smaller values | Local stopping criterion |
| Return the passing end of the integer search | Failure preservation |
| Accept an out-of-range schedule digit | Valid carry |
| Keep a deletion when the candidate passes | Minimizer invariant |
| Skip the read copy | Exact destination contents |
| Append a payload byte twice | Partial payload contents |
| Write a little-endian length | Exact encoded wire bytes |
| Discard a decoder chunk suffix | Decoder loop agrees with the scan |
| Discard the suffix after a head byte | Head scanner transition |
| Send the suffix to the grammar instead of the collected head | Exact public grammar decision |
| Accept a one-digit percent escape | Target suffix invariant |
| Reject port 1 | Host decision |
| Ignore duplicate Host | Header state transition |
| Drop the HTTP body prefix | Exact appended bytes |
| Omit a PostgreSQL parameter value | Complete Bind field |
| Accept a malformed ReadyForQuery field | Exact status byte |
| Omit a digit during ID accumulation | Decimal parser invariant |
| Count previously installed migrations as pending | Exact forward migration count |
| Admit a quote at the start of an identifier | Identifier grammar |
| Match an unrelated parent key | Exact key index |
| Ignore the accepted count | Remaining-byte accounting |

For your own trusted program, supply a crate directory with `src/main.rt`, an alternative main file and the exact goal identifier printed in the compiler's suggested import.

```sh
scripts/expect-rejection ./program ./bad-main.rt my_function-returns-goal
```

The original must prove first. The changed copy must then fail with a single unresolved tactic error naming that goal. The command checks diagnostics for this compiler revision and fails closed on other formats. Both builds use fresh caches. Neither program is executed. The command copies only src, specs, lemmas and proofs. Limit use to trusted, self-contained crates compatible with rattle-run. To demonstrate that the implementation is constrained, keep its contract unchanged and edit only the function body.

## Separate crates

For development with [Bazel 9.3.1 and upstream's build instructions](https://github.com/anthropics/rattle/blob/main/rattle/README.md), use the complete upstream tree including `antt` and `x86-model`. Set `RATTLE` to the absolute path of its inner `rattle` folder containing `MODULE.bazel`. With a compiler built from source, run from Rattle Pack's root.

```sh
bazel test --override_module=rattle="$RATTLE" --test_output=errors //crates/...
bazel build --override_module=rattle="$RATTLE" //examples/notes:notes //examples/dispatch:dispatch
bazel run --override_module=rattle="$RATTLE" //examples/stream-lab:demo
bazel run --override_module=rattle="$RATTLE" //contracts:accounting
```

For the prebuilt route, use a disposable upstream checkout at the stated revision. Run `rattle-bazel-setup "$RATTLE"` there, then include `--define checked=take` on each Bazel command to use the bundled library checks. This requires trusting the distribution. A library build alone does not validate all obligations in a linked client.

## Fast local loop

With Python 3, stable Rust, rustfmt and Clippy installed, run `scripts/check`. Rattle loads the `.rt` sources directly. The default Cargo feature `rust-compat` selects a checked-in Rust view of each module. Keep this feature enabled for Cargo. After changing any contracted function run `scripts/project` to regenerate the views. The script removes supported contract lines, the proof import and Rattle attributes, then formats the remaining implementation. CI compares each result byte for byte. The Rust binaries themselves carry no Rattle verdict. This path needs no network, third-party Rust dependencies, Rattle installation or Linux VM. The check also builds both database guide snippets in a fresh Cargo project with only `pack_db` and runs the offline schema preview. Use `cargo test -p pack_frame` to narrow the run to one package.

For a single command that tests the crates, runs the integrated demo and contract program, and runs the root and database README snippets in a fresh consumer module, use `RATTLE=/absolute/path/to/rattle/rattle scripts/bazel-check`. CI runs the same command in two parts. Pass `packages` to check the workspace or `consumers` to build the standalone applications from another module. Set `CHECKED=take` only when using the recorded library evidence. This gate needs network access for Bazel dependencies.

### Hosted Bazel cache

Main pushes build cold and publish one day of Bazel theorem and contract
actions after successful jobs. PRs and manual runs only accept matching
archives from the latest successful Check push on main. The runner image,
workflow and build scripts partition the cache. Bazel validates action
inputs within each partition. A miss falls back to a cold build. Look for
`Restored` and `disk cache hit` in each Bazel log. Tests, verdicts and the
isolated mutation controls still run. Omit `BAZEL_DISK_CACHE` to bypass
reuse. Never point it at an untrusted directory.

### Single-example PostgreSQL jobs

The nine standalone examples can reuse an executable built with `--proved`
on a successful main push. The cache identity includes the entire mounted
DB tree, staging logic, compiler and image pins, workflow, mode and runner
image. A DB source or proof edit invalidates every DB example. The
current SQL scripts always exercise the binary in fresh containers.
Notes and Dispatch still build from scratch. Use `scripts/showcase fields`
(or another example) to reproduce a cold run. Run `scripts/test-ci-seed`
on Linux to exercise the trust boundary with offline fixtures.
