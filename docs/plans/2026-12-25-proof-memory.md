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
