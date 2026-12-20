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

## Functional contracts

The public codec calls the implementations in `src/verified.rt`. Its Rattle
contracts specify how bytes move through the codec.

- Encoding accepts exactly the lengths within the configured limit. The
  encoded bytes are the big-endian length prefix followed by the original
  payload in order.
- Every header byte extends the prefix by one base-256 digit. After four
  bytes, the step compares the decoded length with the inclusive limit and
  clears the prefix state.
- Each accepted payload byte decrements the remaining count by one and
  preserves earlier bytes in order. The final byte appends exactly one
  complete payload after the existing output and clears the pending buffer.
  Empty frames use the same exact append operation.

The public decoder constructor, chunk traversal, and EOF check are specified
against an executable-free byte-stream model. The loop proof tracks the
unread suffix and shows that scanning it from the current state and output
agrees with scanning the original input. At loop exit the suffix is empty or
the decoder has rejected the stream. Rejection leaves the saved output intact
and makes the unread suffix irrelevant.

The checked partition theorem compares any finite sequence of chunks with
their concatenation. Both give the same decoder state, emitted frames, and
EOF result, including for empty chunks or an oversized prefix. An individual
call reports the error once that call reaches the offending prefix. The
allocation behavior is the underlying vector implementation's.

Tests exercise every single split of concatenated frames, all pairs of cuts
around a rejected stream, and one-byte chunks of a frame with a multibyte
length. Cargo runs the generated Rust projection of the same implementations.
