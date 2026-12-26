# pack_http_client

A bounded synchronous HTTP/1.1 client for small, explicitly configured upstreams.
It uses std plus pack_http. Request serialization and response framing live in the
wire crate; the client owns TCP, budgets and policy. This is a preview. For opt-in Linux HTTPS, use
[pack_https_client](../https_client) with an explicit PEM root bundle.
The plain API remains fail-closed for HTTPS.

## Run an actual upstream exchange

With stable Rust and Python 3, from the repository root:

```sh
scripts/http-client
```

This builds the public example offline and runs it against disposable loopback mocks.
It checks typed POST bytes, repeated headers, fixed/chunked/EOF bodies, HEAD, interim
responses, ordinary 404, size/framing rejection, refusal, elapsed timeout despite
progress, shared admission, no POST replay and no credential-bearing redirect follow.
It contacts no public server. With the existing pinned Rattle tools on PATH:

```sh
scripts/rattle http-client /tmp/http-client
scripts/http-client /tmp/http-client
```

The normal native targets are `//crates/http_client:http_client_test` and
`//crates/http_client:local_upstream`; they are added to the existing package gate.
Both paths use the same executable acceptance. No existing check is removed.

## Use one resolved upstream

Cargo consumers need only `pack_http_client = { path = "../rattle-pack/crates/http_client" }`.
For native consumers depend on `@rattle_pack//crates/http_client:pack_http_client`
and `@rattle//library/std`.

```rust
use pack_http_client::{Client, Endpoint, Limits, Scheme};
fn main() {
    let client = Client::new(Limits::default()).unwrap();
    let address = "127.0.0.1:8080".parse().unwrap();
    let endpoint = Endpoint::new(Scheme::Http, address, b"localhost:8080").unwrap();
    let mut request = client.post_json(b"/orders", b"{\"quantity\":2}").unwrap();
    request.header(b"Accept", b"application/json").unwrap();
    let response = client.send(&endpoint, &request).unwrap();
    assert!(response.status >= 200);
}
```

The caller chooses and authorizes the resolved SocketAddr and logical Host authority.
No DNS occurs inside Client. Authority uses the existing ASCII Host/port subset;
IPv6 literal authorities, userinfo and arbitrary URL parsing are not supported.
Native acceptance covers IPv4 loopback. HTTPS construction returns UnsupportedTls
before any connection; it cannot downgrade to HTTP or disable certificate verification.
The separate HTTPS companion shares admission, request encoding and response
parsing through Client::prepare. It supplies its own authenticated transport.

`get` and typed `Method`/`ContentType` request construction own bounded bytes.
`post_json` labels caller-provided representation bytes; it does not serialize or
validate JSON. Reuse an existing JSON library for dynamic values. HEAD request bodies
are rejected. The body is fixed length; streaming uploads are not exposed.

Application headers append atomically, preserve repeats/order, and use the wire
encoder's 32-field/4096-byte caps. Names are tokens; values are ASCII/HTAB without
CR/LF. Framing/hop-by-hop and encoder-owned fields are reserved. Content-Type comes
from ContentType; Host comes from Endpoint; Connection is close. Expect and
Accept-Encoding are also reserved. The client requests identity coding and rejects
compressed response bodies instead of silently inflating them.

## Bounds and policy

Defaults: request head 8192 bytes, request body 65536, response head 8192, response body
65536, chunk/trailer framing 8192, four shared in-flight operations, four informational
responses, two-second connect/operation budgets and five-second whole exchanges.
Limits are inclusive; body caps may be zero. Positive timing/head/framing budgets
and 1..32 admission slots are required; at most 16 informational responses may be
configured. Header names/values and Vec metadata add bounded per-field costs; Vec
allocation capacity has its usual bounded growth overhead. Caller-owned Requests/
Responses can be retained or edited by the caller outside exchange ownership.

Cloned clients share admission. There is no queue or background thread. Admission
uses at most 32 CAS attempts, then returns Busy; it has no fairness guarantee. New
Client instances own independent budgets. Permits and the single socket release on
all ordinary returns/errors. Request bytes are revalidated against the sending
client's limits, even when built by a different client. Encode/limit errors occur
before connecting. Connect, partial writes and reads use the smaller remaining
elapsed/phase budget; elapsed time is checked around I/O and before returning success.
DNS before construction is excluded. OS timer precision/scheduling and bounded CPU
work cannot be preempted, so this is not a real-time execution guarantee.

Every exchange uses exactly one connection and request attempt. Interrupted syscalls
continue that same attempt within its budget. No method is retried automatically.
Non-2xx statuses are ordinary responses. Redirects are always returned without
following, including POST 307/308; no credentials can be forwarded by an automatic
redirect. There is no environment proxy, cookie jar, auth discovery or connection pool.
Manual follow/retry/address policy is caller-owned.

Errors expose Kind, Phase and request_may_have_been_sent, without raw I/O messages,
URLs, headers or bodies. After any write may have been attempted, the uncertainty
flag is conservative: a failed response may follow a completed upstream side effect.
Reconcile before retrying writes. Request/Response/Endpoint Debug is redacted, and
the client emits no logs. Explicitly logging their public data remains caller policy.

## Response subset and evidence

Status lines accept HTTP/1.0 or HTTP/1.1 and codes 100..599; upgrades are rejected.
Field syntax/OWS and head scanning reuse pack_http's existing components. Duplicate
Content-Length, TE+CL, unsupported transfer coding, malformed chunks and forbidden
trailers fail explicitly. Fixed-length, close-delimited and basic chunked responses
are decoded; chunk extensions are deferred. Chunk size lines, inter-chunk CRLF and
trailers share the framing cap. Trailer fields additionally use the application-field
caps/reserved policy and stay separate from headers. Compressed body coding is
rejected; metadata-only HEAD/304 does not decode a body. HEAD/204/304 and informational
responses preserve no-body semantics; informational heads are counted, not accumulated.
Surplus bytes already read after a framed final response are rejected. The socket
always closes; later unsolicited bytes can never become another exchange's response.
EOF completes only close-delimited bodies; incomplete lengths/chunks/heads fail.

New response semantics and transport/policy are runtime-tested, not new functional
postconditions. Native proof-enabled compilation and existing verified head/grammar
helpers do not prove complete client/RFC/TLS behavior. Existing request contracts and
negative controls remain unchanged. Payload accumulation also calls the existing
verified prefix/body helper. `Response::text` is a strict UTF-8 view only, without
charset conversion or JSON decoding. The [plan and primary-doc capability comparison](../../docs/plans/http-client.md)
records priorities. Built-in TLS, deadline-aware DNS, pooling, arbitrary streaming, compression,
chunk extensions, HTTP/2, automatic redirects and broad reqwest/ureq parity remain gaps.

### Caller-owned hostname resolution

Use `ResolvedHost` to bind a bounded, caller-supplied address snapshot to a DNS
hostname. Resolve and authorize destinations before construction; this helper does
no DNS IO, authenticity check or caching. It accepts 1–8 ordered addresses and a
strict ASCII DNS name, then selects one address explicitly:

```rust,ignore
use pack_http_client::{ResolvedHost, Scheme};
let addresses = ["127.0.0.1".parse().unwrap()]; // supplied by your resolver/configuration
let resolved = ResolvedHost::new(b"upstream.test", &addresses).unwrap();
let endpoint = resolved.endpoint(Scheme::Http, 8080, 0).unwrap();
// Host is upstream.test:8080; no other address is tried automatically.
```

There is no implicit DNS budget in `Client::send`; its elapsed timeout starts at
send. Refresh and lookup deadlines belong to the caller. ResolvedHost never enables HTTPS on the plain API.
The [original transport audit](../../docs/plans/http-native-transport.md) records
the DNS primitives and the requirements for the separate HTTPS companion.
