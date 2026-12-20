# Development priorities

One repository keeps the examples, proof checks and API changes together. The three libraries depend only on the standard library. A consumer can take any one without the demo. The format is deliberately small so a different codec can reuse both test libraries.

## Implemented through v0.2

| Priority | Work | Verification |
| --- | --- | --- |
| P0 | Byte assertions, seeded byte, integer and printable ASCII checks | First mismatch proof, reproducible vectors, direct replay and bounded shrinking |
| P0 | Scripted transport and bounded framing | Transfer, encoding and per-byte state transition contracts |
| P0 | Negative proof checks | Five deliberate errors, plus harness tests for stale, unrelated and crash diagnostics |
| P1 | Enumerate read and write schedules, minimize the input and schedule | Replay the saved witness in a second process and test the repair against 115,200 combinations |
| P1 | Functional contracts on production operations in each library | [Proof scope and limitations](verification.md#functional-coverage) |

## Next investigations

| Priority | Work | Exit check |
| --- | --- | --- |
| P2 | Compose decoder steps | Show that every partition of the same wire yields the same completed frames and decoder state. |
| P2 | Second protocol consumer | Run the same fault corpus through an independently implemented codec. |
| P2 | HTTP integration | Compare message boundaries against a written grammar and a separate reference, including fragmented bodies and persistent connections. |

## Design references

- [Go testing/iotest](https://pkg.go.dev/testing/iotest) uses ordinary I/O interfaces so code under test needs no special hooks.
- [Rust proptest](https://docs.rs/proptest/) makes counterexample reduction a central part of a property check. Here the predicate receives raw bytes and the user sets a hard attempt budget.
- [Tokio's length-delimited codec](https://docs.rs/tokio-util/latest/tokio_util/codec/struct.LengthDelimitedCodec.html) separates message framing from a particular transport.
- [Hypothesis](https://hypothesis.readthedocs.io/) emphasizes small reproducible failures. Keep the generator's sample vectors under test when changing its implementation.

The project is independent of upstream compiler development. No runtime, hosted service or package registry is required for the libraries.
