# Bounded outbound HTTP client

Base: public main f0192a0 (#46). Local-only coherent client slice; no DB changes or
cloud publication. No existing outbound HTTP client or response decoder exists.
pack_http owns request grammar/fields, verified bounded head scanning, decimal length
and response encoding. Native std exposes TCP/timeouts but no TLS/certificate verifier.

## Primary-doc capability comparison and priorities

[Go net/http](https://pkg.go.dev/net/http#Client) has request/response headers, whole
exchange timeout, redirect policy and transport reuse; non-2xx is a response. Its
default redirect policy stops after ten requests. [reqwest blocking](https://docs.rs/reqwest/latest/reqwest/blocking/struct.ClientBuilder.html)
exposes connect/overall timeouts, redirect/retry policies, TLS backends and compression.
[ureq](https://docs.rs/ureq/latest/ureq/) provides a synchronous agent with pooling,
TLS/root-certificate choices and typed body conveniences. These are reference surfaces,
not parity claims. [RFC 9112](https://www.rfc-editor.org/rfc/rfc9112.html#section-6)
defines response body framing.

1. Keep wire ownership in pack_http. Reuse its validated line/field/Host grammar,
   decimal length and verified head scanner. Add bounded outbound head serialization
   and response parsing, not a second handler/client-side header parser. Preserve
   request grammar contracts and bytes. New response semantics are runtime-tested;
   existing helper contracts are not a new response-framing theorem.
2. Add std + pack_http-only pack_http_client: typed methods/content type, validated
   application headers, redacted debug/errors, explicit resolved SocketAddr + HTTP
   authority, one connection per exchange and shared bounded in-flight admission.
   No DNS is performed inside the deadline. Callers own resolution/address policy.
3. Positive connect, operation and whole-exchange budgets. Limit request head/body,
   response head/body, chunk/trailer framing bytes and informational responses.
   Check remaining time around every I/O; interrupted syscalls stay in one attempt.
   Return partial-send uncertainty without retrying. No implicit new connection or
   operation replay for any method. Non-2xx remains an ordinary bounded response.
4. Safe redirect policy is return-without-following for every method/status. Never
   copy credentials to another authority. No proxy/env/auth/cookie discovery.
   Ask for identity content coding and reject compressed bodies; no hidden inflation.
5. Fixed-length, EOF-delimited and basic chunked bodies, HEAD/204/304 and bounded
   informational heads. Reject CL/TE ambiguity, duplicate lengths, unsupported coding,
   upgrades, malformed chunks and forbidden trailers. Preserve repeated field order.
   Chunk extensions are explicitly deferred, not silently misparsed.
6. Runnable local mock acceptance through Cargo/native/fresh public consumer: valid
   GET/typed POST, framing/splits/bounds, no-body semantics, no redirect credential
   forwarding, no POST replay after an uncertain response, elapsed timeout despite
   progress, refusal/EOF errors, admission release and no secret output.

## Explicit next milestones

HTTPS construction returns UnsupportedTls before network access. Do not expose a
certificate-verification bypass or downgrade to plaintext. A separate TLS milestone
must integrate a maintained native-compatible verified transport, hostname/SNI and
trust-store ownership, certificate failure tests and handshake deadline. No custom
cryptographic implementation. Also defer DNS/deadline-aware resolver, pooling,
streaming/compression, automatic redirects, HTTP/2 and broad mature-client parity.
Normal hosted checks remain intact and gain scoped client tests/build/acceptance.

## Capability benchmark (not a throughput benchmark)

| Surface | Primary-document baseline | This slice |
| --- | --- | --- |
| Request/body | Go Request; reqwest/ureq builders and body helpers | Typed methods/content labels, validated bounded fields and bytes; no new JSON implementation |
| Response | Mature clients expose status/headers/body | Fully owned bounded strict HTTP/1.x subset, with separate trailers |
| Time | Go whole exchange; reqwest connect/overall; ureq timeout configuration | Positive connect/operation/elapsed budgets, explicit resolved address; no hidden blocking DNS |
| Redirect | Go and reqwest default to at most ten hops; configurable policies | Never follow; preserve response and credential scope |
| TLS | Mature clients use established TLS backends and trust configuration | UnsupportedTls before network; native std audit found no verifier/transport |
| Resource reuse | Go transport, reqwest client and ureq agent reuse connections | One owned connection per call, bounded shared fail-fast admission; no pool |
| Recovery | Mature transport policy varies | No replay/reconnect for any method, explicit uncertain-send flag |

A local review tightened admission to a bounded 32-attempt CAS loop and rechecks the
elapsed budget after response parsing before success. Shared helper visibility changes
are crate-internal only; `.rt` source and generated Rust are committed together.

## Local checkpoint evidence

`scripts/check` passed on the final source (542 unit/doc tests across the workspace,
plus the existing executable acceptance gates and new mock upstream acceptance).
The normal proof-enabled pinned native build passed for a separate consumer using
only `pack_http_client` and native std. Both HTTP wire/client native test targets
passed, and the same mock upstream acceptance passed against that native binary.
These compiler gates do not establish a new whole-response or network theorem;
response/client behavior above is covered by runtime tests. Hosted CI and publication
are left to the parent review workflow; no cloud push or merge was attempted.
