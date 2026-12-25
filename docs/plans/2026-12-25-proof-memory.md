# Native proof memory experiment

Tier 3, clean cdc1f55 in rattle-pack-ci-release. Public hosted runners
only. No DB, version, trust policy, coverage or timeout changes.

## Coverage audit before editing

Release main 51692227727 passed 20 jobs in 81m34s (464.8 runner minutes).
Previous main 51663687712 took 54m26s (414.2). Compare whole jobs and
first Bazel commands separately. Peak swap is host-wide.

| Surface | Distinct risk and overlap | Release main observation |
|---|---|---|
| Cargo and scripts/check | Rust compatibility, formatting, guides, rejection, HTTP and wire behavior. Shared examples also exercise a different compiler. | 512 test attributes under crates, not an execution count |
| Native core | Shrink, IO, frames, log, HTTP, server and replay plus 24 targeted mutations and ignored-contract control. Positive runs cannot prove rejection. | Retain every control |
| Package gate | Library typing, standalone test specifications and harness proofs with contract records are distinct. Dispatch links regular dependencies. Bazel coalesces identical actions inside the invocation. | 4450.506 s first batch, 1471.12 s critical path, 12982 MiB swap |
| External guides | Fresh module resolution, independent dependency boundaries, mounted HTTP. Same source as packages but external action paths and validations differ. | DB 1566.617 s, consumers 1883 s, 13529 MiB swap |
| Linked client examples | Models, typed queries and associations check different public calls in staged source form. Shared model compilation repeated. | Models 1687 s, 15067 MiB swap |
| Live PostgreSQL | Constraints, fields, migrations, bulk, upserts, nesting, lending, isolation and locks test distinct SQL outcomes. Dispatch exercises service composition. Notes shares upgraded state with parameter and transaction clients. | Dispatch 1818 s, 15756 MiB swap |

## Decision and gates

No demonstrated redundant semantic check. Before introducing the four
package and two consumer producer groups explored on ci/native-cold-analysis,
measure a cheaper change. Reduce worker count on large Rattle theorems
and linked database clients. The pinned rules document increased memory
per worker. Fail on upstream rule drift. Keep the compiler binary, specs,
contracts, harnesses, proof mode and action cache filter unchanged. Workflow
and showcase hashes intentionally invalidate old seeds. Slower serial CPU
work is the main risk. Compare cold PR and main with the same source,
image, runner minutes, swap and failures. Require exact-head green CI and
measured improvement before merge. Verify main publication, then measure
ordinary PR restores and changed DB misses. Revert if paging or elapsed
time regress. No cache sharing between external and package namespaces.

## Stop single-worker trial and split the existing proof graph

Run 51725090025 at df215c5 used 776.4 runner minutes over 150m27s.
16/20 passed. Packages (159900716784) timed out with 15914 MiB peak
swap, 116 MiB minimum available and zero OOM kills. Dispatch, isolation
and lending timed out with 13437, 13369 and 13853 MiB swap. Consumers
passed in 3501 s with 14348 MiB swap. Revert worker changes.

| Package action, last progress seconds | release | single worker |
|---|---:|---:|
| model theorem | 859 | 2611 |
| model tests, two distinct actions in observed order | 955, 1170 | 2906, 2501 |
| model contracts | 127 | 264 |
| model test contracts | 187 | 191 |

These are lower bounds. Progress labels do not identify which test
action is linked. The external report on issue 41 of about 25 GB for
model tests is consistent with pressure but cannot isolate the cause.
The 64 tests span schema (20), database (13), select (26) and library
(5). Moving them would alter private access and harness contracts while
leaving the regular theorem. Keep all intact. Instead expose the pinned
rule's regular typing output, standalone test theorem and linked test
theorem on three optional runners. Time each separately. Compare the
slowest plus final gate against the old package span, counting all runner
minutes, queue and transfer. A single large proof still sets a floor.

Only accelerate main and internal PRs touching model or proof machinery.
Use the same workflow run and attempt, explicit producer outputs and
fresh private caches. No branch cache, fork import, verdict or test reuse.
Verify producer digest before extraction. Reject cache conflicts. Always
run the original full gate even on missing acceleration. Recheck Bazel
action identity, actual disk hits, memory and original 20 results. Keep
the separate consumer, rejection checks and all live tests. Revert the
shards on regressions. Do not modify DB sources or bump timeouts.
