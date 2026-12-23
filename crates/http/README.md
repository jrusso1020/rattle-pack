# pack_http

A bounded byte parser and response encoder for a strict HTTP/1.1 origin-server subset. The parser consumes at most one request per call, preserving any pipelined bytes for the caller.

## Request syntax

- Exactly three request-line fields with one ASCII space between them. The method is a nonempty [HTTP token](https://www.rfc-editor.org/rfc/rfc9110.html#section-5.6.2), the target begins with `/` and contains a URI path and optional query, and the version is `HTTP/1.1`. Percent escapes must contain two hexadecimal digits. Method and target are returned verbatim for application routing.
- Lines end with CRLF. Each header contains a token field name, an immediate colon, and a value of visible ASCII bytes, spaces, or horizontal tabs. Optional whitespace around values is stripped. Field names are case insensitive. A blank line ends the head.
- One nonempty `Host` is required. This subset accepts dot-separated ASCII labels composed of letters, digits, and internal hyphens, optionally followed by a decimal port from 1 through 65535.
- At most one `Content-Length` is allowed. It must contain one or more decimal digits and specifies exactly that many raw body bytes. With no length field, the body is empty.
- Transfer coding, protocol upgrades, CONNECT, and expectations are rejected. A `Connection` field is a comma-separated list of tokens. A case-insensitive `close` token requests connection closure. All validated fields are retained for application access.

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

The contract on `RequestParser::push` relates the concrete head decision to the
exact collected bytes and configured body limit. The grammar model covers
request-line splitting, the returned method and target bytes, URI percent
escapes, CRLF lines, field names and values, optional whitespace, Host labels
and ports, Content-Length, Connection tokens, and unsupported fields. It also
specifies error precedence as the parser walks fields in wire order. The
parser checks Content-Length syntax and its limit after validating those
fields and the required Host. The decimal proof shows that rejecting an
oversized prefix gives the same result as comparing the complete mathematical
value to the limit. The stream contracts describe normal returns, which may
require allocation.
[Grammar atoms](specs/GrammarAtoms.antt) · [Head grammar](specs/GrammarHead.antt)
· [Stream model](specs/Lib.antt).

Unit tests cover every split of a two-request pipeline, inclusive bounds,
sticky failures, EOF, grammar and error precedence, overflowing lengths, and
binary and HEAD response encoding. The native mutation checks verify that
the proofs reject passing the wrong bytes to the grammar, accepting a
one-digit percent escape, rejecting port 1, and accepting a second Host.

```sh
cargo test -p pack_http
bazel test //crates/http:http_test
```

## Application headers

`Request.headers` owns original field-name bytes and OWS-trimmed values in wire
order, including Host and framing fields. `header_values(name)` matches ASCII
case-insensitively and returns every value without comma joining. Applications
must define duplicate policy (the authorization example requires exactly one).
Retention happens in the validated grammar walk, not a handler-side reparse.
The inclusive parser head cap bounds total copied name/value bytes and field count;
a field consumes at least four head bytes. Vec metadata adds bounded per-field cost.
Manually constructed Requests are caller-owned and are not parser-bounded.
Request debug output is redacted; deliberate logging of its public data needs care.
Adding `headers` changes Request struct literals in this experimental API.

`encode_response_headers` extends typed encoding with up to 32 application fields
and 4096 serialized field bytes (name + value + four delimiter bytes each).
Token names and ASCII values are validated; CR/LF, controls except HTAB, and non-ASCII
are rejected. Framing, hop-by-hop, Host and encoder-owned fields are reserved,
case-insensitively. Repeated permitted fields retain order. Validation fails before
encoding. Existing serializers remain byte-compatible. These serialization checks
are runtime evidence, separate from the grammar contract's retained-field model.

## Outbound wire components

`encode_request_head` validates the existing origin-request grammar/Host and bounded
application fields, then emits a fixed-length close/identity request head. It does
not copy the body; the caller writes those representation bytes once. The outbound
client adds transport limits and policy in [pack_http_client](../http_client).

`ResponseParser` incrementally decodes one bounded HTTP/1.0 or HTTP/1.1 response using
the existing verified head scanner, line/field grammar and decimal length helper.
It supports fixed-length, EOF-delimited and basic chunked bodies, preserving repeated
headers and separate bounded trailers. HEAD/204/304 and informational heads have no
body. Head, body and framing metadata have separate inclusive caps. Duplicate lengths,
CL/TE ambiguity, malformed chunks, unsupported codings/upgrades and forbidden trailers
are errors; failures are sticky. Chunk extensions and non-ASCII fields are outside
the subset. `finish` completes only close-delimited bodies; other incomplete states
report UnexpectedEof. A delivered parser cannot be reused. See the client guide for
exact limits/error policy. This new response grammar has runtime split/bounds evidence;
it is not covered by the existing request grammar's functional postcondition.
