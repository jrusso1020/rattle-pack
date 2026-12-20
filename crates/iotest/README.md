# pack_iotest

In-memory implementations of `std::io::Read` and `std::io::Write` for testing how stream consumers handle short transfers, interruptions, errors, EOF, and zero progress.

`ScriptedReader::new(input, steps)` borrows the input and a slice of `ReadStep`s. `Limit(n)` caps a single transfer, `Error(kind)` returns that I/O error without moving the input cursor, and `Eof` ends the stream even if input remains. At natural EOF and after scripted EOF, every read returns zero.

`ScriptedWriter::new(steps)` borrows a slice of `WriteStep`s. `Limit(n)` accepts only a prefix, `Error(kind)` returns that I/O error, and `Zero` reports zero progress on one call. Inspect the accepted bytes with `written()`. Flush succeeds and leaves the script in place.

Each nonempty read or write takes one step while its script is active. Once the script is exhausted, transfers proceed normally. Empty buffers always return zero and leave the script in place. `Limit(0)` behaves as `Limit(1)`; use `Eof` or `Zero` to force zero progress.

The example retries interruptions through `read_exact` and `write_all`, checks an early EOF, and checks the captured bytes.

```sh
cargo test -p pack_iotest
cargo run -p pack_iotest --example short_io
```
