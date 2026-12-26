# pack_https_client

Opt-in HTTPS for the [bounded HTTP client](../http_client). Linux research
preview. Requires a C compiler, ar and system OpenSSL 3 headers and libraries.
This standalone Cargo workspace leaves the plain client's dependencies unchanged.

## Use one authorized upstream

For a fresh Cargo project adjacent to the repository, add this dependency.

```toml
[dependencies]
pack_https_client = { path = "../rattle-pack/crates/https_client" }
```

This example takes a PEM root bundle and a port for a local service with a
certificate for upstream.test. Supply your own authorized IP snapshot and origin
together. Keep path and query in the HTTP request, separate from the origin.

```rust
use pack_https_client::{Cancellation, Client, HttpsClient, Limits, Origin};

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let http = Client::new(Limits::default()).unwrap();
    let tls = HttpsClient::new(http.clone(), &args[1]).unwrap();
    let url = format!("https://upstream.test:{}", args[2]);
    let ips = ["127.0.0.1".parse().unwrap()];
    let origin = Origin::new(url.as_bytes(), &ips, 0).unwrap();
    let request = http.post_json(b"/orders", b"{}").unwrap();
    let response = tls.send(&origin, &request, &Cancellation::default()).unwrap();
    assert_eq!(response.status, 200);
    assert_eq!(response.body, b"done");
}
```

The strict origin is lowercase `https://`, an ASCII DNS name and optional
decimal port 1–65535 without leading zeros. The default is 443. Explicit ports
remain in Host. Userinfo, IP literals, fragments, paths, search suffixes and
IDNA conversion are outside this API. Caller-owned resolution and authorization
must bound lookup time, validate destinations and refresh the snapshot of 1–8
addresses. No resolver runs during `send`. Trust-file IO occurs at construction.
Use a trusted local file and trusted OpenSSL installation and configuration.

## Optional bounded DNS policy

Use `send_resolved` when a trusted local recursive DNS stub can answer one
direct A or AAAA query over TCP. Provide one explicit loopback server, a
positive lookup budget and 1–8 permitted destination IPs from the same family.
The permit and whole-exchange deadline cover lookup through response parsing.

```rust,ignore
use pack_https_client::Resolver;
use std::time::Duration;
let resolver = Resolver::new("127.0.0.1:53".parse().unwrap(), &ips,
                             Duration::from_millis(300)).unwrap();
let response = tls.send_resolved(url.as_bytes(), &resolver, &request,
                                 &Cancellation::default()).unwrap();
```

One connection carries one [length-prefixed DNS message](https://datatracker.ietf.org/doc/html/rfc1035#section-4.2.2)
in each direction. Dialing the local stub is capped at one cancellation slice
(20 ms). Partial reads and writes share the lookup budget. The client checks
cancellation and both deadlines between operations. Responses must fit 4096
bytes and echo the transaction ID and exact question. Accept only 1–8 direct
IN answers, with literal owner names or a pointer to the question. Reject
truncation, aliases, authority/additional records, malformed replies and
answers without an allowed IP. The first permitted address in answer order
wins only after the full answer validates. Host, SNI and SAN validation always
use the requested origin. No search expansion, system resolver, cache,
reconnection, fallback address or plaintext HTTP retry.

DNS itself is unencrypted and unauthenticated on loopback. Only configure a
trusted local stub and use an allowlist appropriate to the requested origin.
This is a narrow stub client, with no DNSSEC validation, general recursive
lookup, UDP transport or system resolver discovery. Existing callers can
continue supplying a snapshot to `Origin::new`. Exhaustive matches must handle
`Phase::Resolve` and `Kind::Resolution`. Lookup errors precede any HTTP write.

## Run against disposable servers

With Python 3 and the OpenSSL 3.5 CLI for the dated test certificates, run from
the repository root. The harness contacts only loopback.

```sh
cargo test --manifest-path crates/https_client/Cargo.toml --locked --offline
scripts/https-client
# With the pinned x86-64 Linux rattleup distribution on PATH
scripts/rattle-https /tmp/local_tls
scripts/https-client /tmp/local_tls
```

The [example](examples/local_tls.rs) uses the public API. Both paths test a trusted
chain, identity and observed SNI, wrong hostname, unrelated CA, expired leaf,
missing intermediate, plaintext rejection, cancellation before connect and during
connect/handshake/read, stalled connect/handshake/read/write, total timeout despite
progress, authenticated EOF and abrupt truncation. The harness checks for extra
connections. Linux backlog saturation keeps a real TCP connect pending without
changing the routing table. The IPv6 case uses ::1 with the same DNS identity and
reports when the host lacks IPv6 loopback. The DNS fixture checks A and AAAA routing, wrong-host rejection after lookup,
partial-frame cancellation and timeout, total budget, size, count, transaction
ID, owner name and address authorization. No public DNS or external route is used.

For a separate native source file, run
`scripts/rattle-https /tmp/reader /absolute/path/to/src/main.rs`.
This uses the repository's staged single-crate layout with the
[pinned compiler](../../docs/verification.md) and an explicit foreign image.
It is independent of the plain client's Bazel target.

### Explicit Bazel targets

With [Bazel 9.3.1 and the pinned Rattle checkout](../../docs/verification.md)
set up for prebuilt evidence, set RATTLE to the inner Rattle module directory.
Build the library and its linked consumer explicitly from the repository root.

```sh
bazel build --override_module=rattle="$RATTLE" --define checked=take --jobs=2 \
  --sandbox_default_allow_network=false \
  //crates/https_client:pack_https_client //crates/https_client:local_tls
grep '^axiom ' bazel-bin/crates/https_client/local_tls.verdict.axioms
scripts/https-client bazel-bin/crates/https_client/local_tls
```

The manual library target links the C bridge through the same rules_cc version
as pinned Rattle. The binary explicitly names the six allowed foreign functions.
Inspect its verdict for roots, free_roots, start, connected, step and close,
each prefixed with pack_tls_. A library build alone cannot validate a linked
application. For a source-built toolchain omit the checked=take flag. Hosted
checks are unchanged and do not run this optional target.

## Budgets and cancellation

The HTTP client and its clones share admission with HTTPS. The same encoding,
size, framing and response policies apply. TCP and TLS handshake each have a
connect_timeout cap. Each read or 4096-byte write has an io_timeout cap.
The single timeout starts at preparation and bounds all of them. Use one
Cancellation per operation and share it via Arc. Another thread can call
cancel(). Nonblocking IO polls in at most 20 ms slices. Cancellation and expiry
are checked between calls. Scheduling, certificate verification and other CPU
work are not preemptible. A cancellation racing completion may lose that race.

Each attempt uses a fresh connection, no redirects, no retry and no pool.
After any write attempt, a failure can follow an upstream side effect. Check
request_may_have_been_sent and reconcile before retrying. Kind::Certificate
indicates failed certificate verification. Kind::Tls covers other bridge faults
including socket setup. Kind::Cancelled and Phase::Handshake are also new.
Consumers that exhaustively match the shared enums must handle new variants.

## Foreign boundary

Review [tls.c](tls.c) alongside [bridge.rs](src/bridge.rs). The six private calls
own a root context and one session per send. Only C interprets the opaque handles.
Drop releases each handle and closes the descriptor. Fixed buffers cross the ABI
by reference, with no retained caller pointers between completed operations.
The bridge uses OpenSSL's [host checks and SNI](https://docs.openssl.org/3.5/man3/SSL_set1_host/)
and [nonblocking error rules](https://docs.openssl.org/3.5/man3/SSL_get_error/).
It requires a trusted chain, DNS SAN and TLS 1.2 or newer. No CN fallback,
early data, renegotiation, ALPN offer, client certificate, revocation lookup,
insecure switch or plaintext fallback. Only close_notify can finish a
close-delimited body. The client closes without waiting for a shutdown exchange.

The native verdict is **conditional** on exactly the six named foreign imports,
listed in the output's adjacent `.axioms` file. It checks the staged program
against its contracts. It offers no theorem for the executable, C, OpenSSL, ABI,
certificate policy, timing or full HTTP semantics. See the
[comparison and plan](../../docs/plans/http-client-https.md).
