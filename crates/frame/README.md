# pack_frame

Encode and decode byte messages with a four-byte unsigned big-endian length
prefix. The configured limit counts the payload bytes. A zero-length payload
is a valid frame.

Use `encode(payload, max_payload)` to build a frame and
`Decoder::new(max_payload)` to accept incoming chunks. Call
`decoder.push(chunk, &mut frames)` with each chunk. The decoder appends
completed payloads to the caller's vector and retains a pending header or
partial payload for the next call. It allocates payload storage as bytes arrive.
Set the limit to the largest message your application can process, and drain
the output vector as frames are handled.

At EOF, call `decoder.finish()` to check that the stream ends at a frame
boundary. `TruncatedHeader` identifies a partial prefix and
`TruncatedPayload` identifies an incomplete payload.

`TooLarge` means a payload exceeds the configured limit. On decoding, the
decoder stops at that prefix and ignores any bytes after it. The caller retains
all earlier completed frames, including those from the same chunk. Create a
new decoder for a new stream.

From the workspace root, run `cargo run -p pack_frame --example fragments`.
