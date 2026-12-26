# Opt-in HTTPS for resolved upstreams

[Go net/http](https://pkg.go.dev/net/http#Transport) separates dial, handshake and
whole-request cancellation and constrains retries on reused connections.
[reqwest](https://docs.rs/reqwest/latest/reqwest/struct.ClientBuilder.html)
separates connect, read and total budgets and exposes address overrides.
[HTTPX](https://www.python-httpx.org/advanced/ssl/) verifies by default with
configurable trust and [distinguishes connect/read/write/pool timeouts](https://www.python-httpx.org/advanced/timeouts/).

1. Share bounded preparation, admission and parsing with plain HTTP. Preserve
   UnsupportedTls on the plain API, including all existing negative controls.
2. Add an independent Linux companion with an explicit trust file and a small
   nonblocking OpenSSL 3 bridge. Bind one authorized address to a strict DNS
   identity for SAN checks, SNI and Host. Budget TCP, handshake, writes and reads
   within one exchange and cancel cooperatively across them.
3. Drive a disposable CA and real loopback servers from the example and a fresh
   consumer. Require separate native execution before advertising native support.

No arbitrary URL normalization, implicit DNS, redirects, pooling, retries, early
data, insecure mode, proxies or HTTP/2. Accept only a configured HTTPS origin
and an origin-form request. DNS freshness, lookup deadline and address policy
remain caller responsibilities. No new proof of TLS, foreign code or network IO.
