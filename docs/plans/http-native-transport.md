# Native hostname and HTTPS checkpoint

Parent: `ff6d2052d29f54a1a6889206adcce58bfc6edea1` (bounded HTTP client).
Native source/runtime: Rattle `3237c1496bb7566637d2bacf51c67d8c984d4e56`,
the existing pinned toolchain. This checkpoint does not implement HTTPS or DNS IO.

## Audit and exact blocker

The pinned `library/std/src/net.rt` exports TCP, UDP, addresses, `ToSocketAddrs`
and `dns`. There is no TLS stream, root-store/certificate verifier or SNI adapter
in that library or its Bazel dependency surface (searched TLS/SSL/rustls/OpenSSL/
webpki). `net/lookup.rt` reads hosts and uses DNS; `net/dns.rt` exposes `look_up`.
`net/dns/settings.rt` exposes server/search/timeout/attempt configuration, and
`net/dns/exchange.rt` has per-server deadlines, A/AAAA queries and TCP fallback.
Those are real native resolver primitives, not an absent DNS implementation.
They do not expose the HTTP client's single elapsed deadline or an output-address
cap before allocation. System search domains, attempts and multiple servers can
also expand elapsed work. A synchronous `ToSocketAddrs` call cannot be made
preemptable by checking elapsed time after it returns. No detached timeout thread
or Rust-only resolver is introduced here.

The repository's DB precedent is not a TLS adapter: `crates/db/README.md` excludes
TLS and `crates/db/tools/pack-db` sets `PGSSLMODE=disable`. No DB paths are changed.
Upstream libpq supports chain and hostname validation with verify-full, but this
repository's demonstration does not expose that surface.

The native compiler supports foreign calls, so TLS is not fundamentally impossible.
However, its `docs/REFERENCE.md` limits ordinary Rust package/build-script/link
compatibility. `compiler/backend/abi/ffi/README.md` and `docs/THREAT_MODEL.md`
explicitly put foreign implementations outside executable proof guarantees and
treat foreign contracts as axioms. Linking a maintained TLS library therefore
requires an explicit supported native adapter, ownership/linkage design and trust
boundary review; adding a Cargo rustls dependency alone is not native integration.
No such existing adapter was found in this pinned runtime. Implementing one is a
separate infrastructure milestone, not a socket-stack rewrite in pack_http_client.

## Safe independently usable slice

`ResolvedHost` owns an ordered snapshot of 1–8 caller-supplied IP addresses and one
ASCII DNS hostname (1–253 bytes, labels 1–63, alphanumeric ends, interior hyphens).
It preserves case, address order and duplicates; rejects oversized answers before
copying, empty labels, numeric-only names, trailing dot, URI/userinfo/port syntax
and Unicode. IDNA conversion and literal IP endpoints remain outside this helper;
the existing explicit `Endpoint::new` remains available. This is syntax validation,
not proof of DNS authenticity, authorization, freshness or certificate identity.

The caller resolves under its own budget, authorizes destinations and controls
refresh. A snapshot has no implicit cache or TTL claim. Selecting an explicit
index and port builds a single endpoint; non-default HTTP ports appear in Host.
There is no automatic fallback across the snapshot, DNS lookup during send,
redirect, reconnect or request replay. HTTPS still returns UnsupportedTls before
network IO and cannot fall back to HTTP. Existing raw endpoint construction is
compatible; the new helper adds a safer hostname/port binding for resolved input.
This deliberately avoids a generic transport trait that could silently bypass
TLS verification or make unenforceable deadline promises.

## Required next TLS integration gate

Use a maintained native-compatible TLS backend; do not implement cryptography.
Keep network address, validated DNS server identity and HTTP authority separate,
with identity/authority derived from the same configured host. Require configured
trust roots, certificate chain validation, hostname validation and SNI. Restrict
ALPN to HTTP/1.1 (or explicitly accept no ALPN); reject an unsupported negotiated
protocol. Own and close the socket/session on every failure. Bound handshake
and subsequent TLS reads/writes by remaining exchange time, with explicit TLS
error categories. Do not send application bytes or enable TLS early data before
authentication. No dangerous verifier hook, plaintext fallback or automatic replay.

Before claiming native HTTPS, test the actual native executable with a disposable
local CA and matching leaf: trusted chain/hostname success, unknown CA, wrong
hostname, expired certificate, missing intermediate, observed SNI, non-TLS peer,
stalled handshake deadline, closure, and zero upstream application requests on
failure. Test separate host/address selection without changing certificate identity.
These certificate tests cannot currently exercise a native adapter because none
exists; they are acceptance requirements, not claimed results of this checkpoint.
A bounded DNS adapter should separately demonstrate configurable local DNS responses,
output caps, no search expansion and whole-lookup deadline including TCP fallback;
then provide the same semantics on both native and compatibility paths.

## Primary sources

- [Rust ToSocketAddrs](https://doc.rust-lang.org/std/net/trait.ToSocketAddrs.html):
  address conversion may perform blocking resolution; no deadline parameter.
- [rustls ClientConfig](https://docs.rs/rustls/latest/rustls/client/struct.ClientConfig.html):
  explicit trust roots, SNI and provider configuration; a mature backend reference,
  not a claim that this pinned compiler can directly consume the crate.
- [libpq SSL support](https://www.postgresql.org/docs/current/libpq-ssl.html):
  verify-full checks chain and hostname; not the local pack_db demonstration.

## Evidence scope

The focused hostname tests cover inclusive limits, ownership, redacted Debug,
ordered IPv4/IPv6 selection, authority ports and fail-closed HTTPS. The existing
real-loopback acceptance entry point now uses a ResolvedHost endpoint and requires
its exact hostname plus actual non-default port on the wire. It retains uncertain
POST/no replay, redirects/no contact, deadlines and resource-limit checks.
Normal proof-enabled native build/test and the same native mock acceptance are
required for this checkpoint. No new network or TLS theorem is claimed.

Local checkpoint result: focused Cargo tests (3 passed), client/example Clippy with
warnings denied, formatting and diff checks passed. The separate native consumer
built with normal proof-enabled rules; the native client test target passed. The
same `scripts/http-client` real-loopback harness passed for both Cargo and native
executables, including unavailable-first/live-second explicit selection and the
exact Host port. Full workspace/hosted gates were not rerun for this scoped addition;
all existing CI checks remain unchanged. No cloud publication was attempted.
