# pack_http

A bounded byte parser and response encoder for a strict HTTP/1.1 origin-server subset. The parser consumes at most one request per call, preserving any pipelined bytes for the caller.

## Request syntax

- Exactly three request-line fields with one ASCII space between them. The method is a nonempty [HTTP token](https://www.rfc-editor.org/rfc/rfc9110.html#section-5.6.2), the target begins with `/` and contains a URI path and optional query, and the version is `HTTP/1.1`. Percent escapes must contain two hexadecimal digits. Method and target are returned verbatim for application routing.
- Lines end with CRLF. Each header contains a token field name, an immediate colon, and a value of visible ASCII bytes, spaces, or horizontal tabs. Optional whitespace around values is stripped. Field names are case insensitive. A blank line ends the head.
- One nonempty `Host` is required. This subset accepts dot-separated ASCII labels composed of letters, digits, and internal hyphens, optionally followed by a decimal port from 1 through 65535.
- At most one `Content-Length` is allowed. It must contain one or more decimal digits and specifies exactly that many raw body bytes. With no length field, the body is empty.
- Transfer coding, protocol upgrades, CONNECT, and expectations are rejected. A `Connection` field is a comma-separated list of tokens. A case-insensitive `close` token requests connection closure. Other field values remain outside application routing.

See [RFC 9112 message syntax and framing](https://www.rfc-editor.org/rfc/rfc9112.html#name-message-format).

## Streaming

Construct `RequestParser` with inclusive limits for head and body bytes. The head counts from the first byte of the request line through the final CRLF. The body grows only as bytes arrive. The same parser can handle subsequent requests on a connection.

Pass each received chunk to `push`. If a request completes, use the returned byte count to pass any rest of the chunk back to `push`. A parse error is permanent and the caller should close the connection. `finish` checks EOF for an unfinished head or body. Apply the request's `close` decision before dispatching any later request.

`encode_response` emits `application/octet-stream` and `encode_json_response`
emits `application/json`. Both provide an exact decimal content length, an
optional `Connection: close` field, and a header that disables content
sniffing. For HEAD, pass the representation bytes and set `head_only` to omit
them from the wire. The caller controls when to close and how to retry writes.

## Verified operations and tests

The running parser's constructor, head loop, body transition, and EOF check
refine the byte-stream model in `specs/Lib.antt`. The head loop stops on the
first CRLFCRLF or when its limit rules out completing the head. The head split
law preserves both the bytes sent to the grammar and the untouched suffix.
The body contract accounts for every appended byte, the length still due,
and the number of bytes left for the caller. The body split law gives the
same body prefix and remainder after splitting the input. The model also
specifies rejection, its persistence, and the distinct EOF results.

The concrete head grammar makes one bounded decision over the exact collected
bytes and configured body limit. The framing proof applies to any grammar
decision, and the callback contract relates the decision to that precise input
under a pure grammar model. Syntax tests cover the concrete grammar rules.
The decimal digit primitive separately proves that excess body lengths are
rejected without overflow. The parser contracts describe normal returns,
which may require allocation.

Unit tests cover every split of a two-request pipeline, inclusive bounds, sticky failures, EOF, header grammar, unsupported framing, overflowing lengths, and binary and HEAD response encoding.

```sh
cargo test -p pack_http
bazel test //crates/http:http_test
```
