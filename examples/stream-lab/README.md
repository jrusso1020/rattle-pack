# Stream lab

Find a byte-stream bug, shrink the input, and replay it without opening a socket.

A successful `write` can leave bytes unsent. Our [demo](src/main.rs) gives the writer five bytes of space. A four-byte header fits. What happens when the payload needs two bytes?

```sh
git clone https://github.com/jrusso1020/rattle-pack.git
cd rattle-pack
scripts/showcase lab
```

Use [rattle-run on x86-64 Linux](../../docs/verification.md), or run the same demo on a Mac with `cargo run --offline -p pack-demo`.

```text
FOUND   seed 42 case 1 reduced 256 bytes to [0, 0] and [1, 1, 0] to [0]
WITNESS v1/0/0/0
REPLAY  wrote 5 of 6 bytes. Missing byte at offset 5. TruncatedPayload.
FIXED   write_all preserved both frames in 512 cases x 225 schedule pairs.
LIMIT   rejected a 257-byte claim at the header. Limit is 256.
HTTP     reference agreed for 16 seeded cases and 651 fault pairs (seed 9132, case 5).
```

The two interruptions turn out to be irrelevant. One short write loses the last byte of a two-byte payload. Replay that case in a fresh process with the printed witness.

```sh
cargo run --offline -p pack-demo -- --replay v1/0/0/0
```

The demo's `v1` format stores write IDs followed by decimal payload bytes. ID `0` accepts up to five bytes and ID `1` interrupts. Exit status 0 confirms the bug and the repair, 1 means the witness no longer fails, and 2 means invalid input. Witnesses contain the actual payload. Use synthetic data before sharing one.

The repair uses `write_all`. For each of 512 payload cases, the demo checks all 15 write schedules against all 15 read schedules through length three. Each side can interrupt or limit a transfer. The test checks that both the original message and a following empty message arrive intact.

## Apply the same test to HTTP

[http_faults.rs](src/http_faults.rs) sends a POST, a GET and an empty POST through scripted I/O and compares the streaming parser with a separate full-buffer reference for the generated messages. It checks 16 seeded cases, then tries 651 write/read schedule pairs on case 5. Five write events give 31 schedules of length zero through two. Four read events give 21 schedules, so the cross product contains 31 × 21 pairs. A mismatch reports the seed, case and schedules. The v1 witness above belongs to the length-prefixed example.

To try a different codec, keep the scripted streams and generators, replace the parser and supply an independent expectation for completed messages and leftover bytes. See [the proof boundary](../../docs/verification.md#functional-coverage).
