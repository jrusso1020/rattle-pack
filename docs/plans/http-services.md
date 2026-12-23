# HTTP services: incremental delivery plan

Base: origin/main `16c94bd`. Implementation and evidence are recorded per slice;
this plan does not claim completion. Work stays in HTTP paths, without DB changes.

## Essentials audit

The existing server has routing, mounted middleware, typed recovery, bounded
sequential sockets and optional elapsed request deadlines. Its parser validates
ordinary fields but discards them; applications cannot implement even a narrow
Authorization or Origin policy. Queries are raw views and JSON responses only
label bytes. One idle client occupies the only serving slot.

Primary comparisons: [Go net/http](https://pkg.go.dev/net/http),
[Express request API](https://expressjs.com/en/5x/api/req/),
[Express JSON middleware](https://expressjs.com/en/5x/api/express/#express.json),
and [Express graceful shutdown](https://expressjs.com/en/advanced/healthcheck-graceful-shutdown/).
Go exposes request headers and bounded body reads, response headers and shutdown.
Express provides ordered middleware and content-type-selected, size-limited JSON
parsing; parsed values still need application validation. These establish useful
small-service essentials, not compatibility targets.

## Ordered reviewable slices

1. **Headers.** Retain owned name/value bytes in the existing validated grammar
   walk, including duplicate order and trimmed values. The existing inclusive
   head cap bounds retained bytes and field count (each field costs at least
   four wire bytes). Preserve field-order errors and defer Content-Length decimal
   validation until after required Host, exactly as today. Update the grammar model
   and native proof gates with the executable change. Case-insensitive lookup must
   expose all values without implicit comma joining. Mounted requests retain fields.
   Responses get explicit byte/count caps, token/ASCII validation and a reserved-field
   deny list covering framing, hop-by-hop and encoder-owned fields; reject before
   serialization. Demonstrate exact synthetic authorization and allowlisted Origin
   middleware without credential logs, reflected wildcard policy or an auth framework.
2. **Inputs.** Specify raw pairs versus decoded UTF-8 query fields, duplicate order,
   missing equals versus empty values, empty query and plus semantics. Bound raw bytes,
   decoded bytes and pair count before allocation growth. Reject invalid escapes and
   UTF-8. Reuse existing JSON parsing/Dispatch validation; gate on content type first,
   retain explicit body/depth caps and map media type, syntax and validation failures
   to bounded responses. Native loopback acceptance includes invalid and valid input.
3. **Concurrency.** Preserve sequential APIs. First test native support for bounded
   workers and owned per-worker contexts. Specify admission/backpressure, worker and
   accepted-connection caps, errors, joining and cooperative stop/drain. Finish active
   responses and prevent future dispatch; synchronous handlers must cooperate and
   cannot be preempted. Test independent clients and stop during active work. If the
   compiler cannot support the public design, keep an isolated spike and record the
   exact failing native construct rather than ship compatibility-only concurrency.
4. **Consumer.** Build a fresh external native consumer using routing, middleware,
   retained fields, decoded query/typed JSON, deadlines and structured correlation;
   include concurrency only after native verification. Update user docs and scope.

Each slice needs focused bounds/error tests, relevant native proof/build checks,
real executable loopback and separate-consumer acceptance, plus unchanged hosted CI
on the exact candidate before merge. Record commit/PR/checks and skipped gates.
Do not progress past a failed contract gate by weakening the contract.

## Deferred milestone

TLS and production transport configuration, arbitrary streaming, HTTP/2, upgrades,
full Express parity and production security claims require separate designs.

## Header slice implementation and evidence

Implemented in the first branch: retained request fields and exact grammar model,
case-insensitive all-values lookup, redacted Request/Response Debug, capped validated
response fields, synthetic authorization and allowlisted CORS with preflight.
Request/Response public ownership stays explicit. Request struct literals need the
new field; Dispatch's HTTP status mapping includes the additive 401/403 variants.
The independent stream-lab reference now retains fields too.

Observed locally: `scripts/check` passed (format/projection, Clippy, workspace tests,
examples, replay/reference comparison, both executable loopback flows and guide
consumers). Pinned `scripts/rattle quickstart` proof-enabled build passed; its actual
binary passed `test-http-quickstart.py --mounted`, including the new header policies.
The pinned archive matched the repository's SHA-256. Recorded standard-library
proof evidence was reused; no new transport or serialization theorem is claimed.
Focused separate-crate Bazel tests passed: `//crates/http:http_test` and
`//crates/http_server:http_server_test`. A fresh external native consumer built
from the guide files and passed the same mounted/header-policy loopback flow.
The new negative control removed the retained-field append and was rejected by
`syntax-update_fields-returns-goal`, with the unchanged baseline accepted.
The final `scripts/check` rerun passed (535 tests including doctests, plus its
other gates). A first negative-control setup used the wrong standalone crate name;
that setup error was corrected before observing the expected proof rejection.

Publication is blocked: pushing `http/service-headers` returned GitHub HTTP 403,
`Permission to jrusso1020/rattle-pack.git denied to jrusso1020.` No remote branch,
PR, hosted candidate CI or merge was created. Keep the local commit/patch; restore
write access before publishing. Do not infer hosted success from local checks.
No checks were removed. The only gate addition is the scoped retained-field negative
control. Later slices remain planned until the first slice can be reviewed and merged.

## Input slice design

Local work proceeds on `http/service-inputs`, stacked on the header commit, while
publication is handled separately. No denied push is retried.

`raw_query` borrows bounded pairs; `decoded_query` owns UTF-8 pairs. Empty query
means zero pairs, but `request_query` still distinguishes no question mark from an
empty query. Nonempty queries split on every `&`, retaining empty segments; the first
`=` separates name from optional value. Duplicate order survives. Percent decoding
runs once after splitting, plus becomes space, and decoded names/values must be UTF-8.
Limits separately bound raw bytes, field count and total decoded name/value bytes.
Raw cap is checked first; pair count before decoding; then names/values in wire order.
A partial result is never returned on error. Raw views do not validate UTF-8/escapes.

`decode_json_body` checks exactly one Content-Type, rejects Content-Encoding, accepts
application/json with optional UTF-8 charset, checks its explicit body cap, then calls
one application decoder. It maps media, cap, syntax and schema failures to 415, 413,
400 and 422 respectively. The socket parser's body cap applies earlier, independently.
No JSON implementation or DB dependency is added to the server library. The example
uses existing pack_db Jsonb/EmbedValue, with the same narrow scalar-schema duplicate
rejection approach as Dispatch. Its single integer count (1..100) permits no commas;
this is an application policy, not a generic duplicate-key validator. Jsonb retains
its existing documented last-key-wins semantics outside that policy. Existing JSON
byte/depth/numeric limits remain in force. No DB library implementation is changed.

Input slice local checkpoint: full `scripts/check` passed (537 tests including
 doctests), native wire/server Bazel tests passed, and Cargo socket acceptance passed
including leading empty query values. The external native consumer build is pending:
its unchanged model test theorem reached about 15 GB resident memory in this 16 GiB
cloud cgroup and was terminated to recover responsiveness. The retry changes only
the local upstream tool checkout's `_LARGE_THEOREM_THREADS` from 4 to 1; no Pack
source, proof obligation, CI configuration or check is removed. This scheduling-only
workaround must be reported with any resulting local evidence. Normal pinned hosted
CI is still required before merge. No publication retry was made.


## Local service checkpoint

The parent imported exact header commit 7b7dfa4 through the normal authorized GitHub
workflow as PR #42. Hosted CI/merge remains with that workflow; this cloud credential
has not retried its denied push. Input is frozen at 177e991. Its final compatibility
and native HTTP/server tests passed, and explicitly unproved native socket acceptance
passed. Both four-thread and one-thread attempts at the unchanged model test theorem
hit the 16 GiB cloud cap and were terminated. The upstream scheduling override was
restored. No native proof-enabled complete JSON consumer success is claimed.

Concurrency is frozen at c30a639 and passed full compatibility, proof-enabled native
build, separate public-library native consumer and independent-client runtime drain
acceptance. See http-concurrency.md. The complete quickstart combines those APIs,
two-second deadlines and bounded structured request correlation. Its fresh Cargo
consumer and explicitly unproved native consumer are checked separately from proofs.
Normal proof-enabled native BUILD files and all hosted gates remain intact.


Complete local quickstart evidence: final `scripts/check` passed (538 tests including
doctests plus all existing gates and the concurrent harness). A newly created Cargo
consumer built using only public path dependencies and passed the full mounted/header/
input/service harness. The exact guide source also passed both a staged explicitly
unproved native build and a separate public-library native consumer with local-only
`proved=False`; socket acceptance includes log overflow with 256 successful dispatches
and an 8192-byte log cap, generated header/log ID correlation, and the elapsed idle
deadline followed by continued service. Normal repository BUILD files retain their
proof-enabled default. These runtime builds do not resolve the native model theorem
resource blocker. No build was run on James's Mac by this session, no DB source was
changed, and no publication write was retried. All layered artifacts retain exact bases.
