# pack_iotest

In-memory implementations of `std::io::Read` and `std::io::Write` for testing how stream consumers handle short transfers, interruptions, errors, EOF, and zero progress.

`ScriptedReader::new(input, steps)` borrows the input and a slice of `ReadStep`s. `Limit(n)` caps a single transfer, `Error(kind)` returns that I/O error without moving the input cursor, and `Eof` ends the stream even if input remains. At natural EOF and after scripted EOF, every read returns zero.

`ScriptedWriter::new(steps)` borrows a slice of `WriteStep`s. `Limit(n)` accepts only a prefix, `Error(kind)` returns that I/O error, and `Zero` reports zero progress on one call. Inspect the accepted bytes with `written()`. Flush succeeds and leaves the script in place.

Each nonempty read or write takes one step while its script is active. Once the script is exhausted, transfers proceed normally. Empty buffers always return zero and leave the script in place. `Limit(0)` behaves as `Limit(1)`. Use `Eof` or `Zero` to force zero progress.

The example retries interruptions through `read_exact` and `write_all`, checks an early EOF, and checks the captured bytes.

```sh
cargo test -p pack_iotest
cargo run -p pack_iotest --example short_io
```

## Explore and replay fault schedules

Define a small ordered alphabet of `ReadStep`s or `WriteStep`s and pass its
length and the maximum schedule length to `Schedules::new`. Call
`next_schedule()` to visit the empty script, then every sequence of IDs
through the length bound, in length-major lexicographic order. The count grows
exponentially with the length bound when the alphabet has multiple steps.
Enumeration is lazy, so callers can stop after the first failure.

Save the IDs and the ordered alphabet to replay a case. `decode_schedule`
validates the IDs and rebuilds the script for either stream. For failures
that depend on the input bytes, save those bytes with the schedule.
`minimize_schedule` tries removing one step at a time and retains only
deletions that preserve the supplied deterministic failure predicate. The
returned schedule has no single removable step that preserves the failure.

## Transfer contracts

The reader uses `read_prefix` to select the lesser of the limit, the unread
input length, and the destination length. Its contract states the exact
count, the destination bytes after copying that prefix and preserving the
tail, and the remaining unread suffix. The writer uses `write_prefix` to
append exactly the prefix allowed by the transfer limit and return its length.
The writer contract describes the result on normal return, since the captured
output may need to grow.

The stream tests check script advancement, early EOF, interruptions, error
recovery, and zero-length operations. The schedule tests check enumeration,
replay validation, and minimization.

The shrinker calls `delete_schedule_step` for each candidate deletion. Its
contract states that the removed ID was at the requested index, every other
ID stays in order, and the schedule gets shorter by exactly one step.

## Schedule contracts

The [production loops](src/verified.rt) use [checked invariants](proofs/Invariants.antt).
The cursor starts with the empty schedule, then returns the exact next ID
sequence in length-major lexicographic order or exhausts the search.
Decoding maps each ID to its alphabet entry or rejects an invalid ID.
When a failing input yields a minimized schedule, it is reachable by
deletions, still fails and passes every single-deletion test. The callback
must compute a stable failure predicate across calls. These guarantees
apply on normal return and do not imply a globally shortest witness.
