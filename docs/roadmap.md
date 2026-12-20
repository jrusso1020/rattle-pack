# Development priorities

One repository keeps the examples, proof checks and API changes together. The three libraries depend only on the standard library. A consumer can take any one without the demo. The format is deliberately small so a different codec can reuse both test libraries.

| Priority | Work | Exit check |
| --- | --- | --- |
| P0 | Reproducible property checks, scripted transport, bounded framing | Reproduce the partial-write bug and validate the repair on both toolchains. |
| P0 | Negative proof checks | Reject a wrong calculation for the intended reason. Fail on stale or unrelated diagnostics. |
| P1 | Replayable read and write schedules | Minimize the payload and the sequence of I/O events together. Replay in a second process. |
| P1 | Functional contracts for progress and message boundaries | Connect the arithmetic model to actual state transitions and reject skipped, duplicated and reordered bytes. |
| P2 | Second protocol consumer | Run the same fault corpus through an independently implemented codec. |
| P2 | HTTP integration | Compare message boundaries against a written grammar and a separate reference, including fragmented bodies and persistent connections. |

## Design references

- [Go testing/iotest](https://pkg.go.dev/testing/iotest) uses ordinary I/O interfaces so code under test needs no special hooks.
- [Rust proptest](https://docs.rs/proptest/) makes counterexample reduction a central part of a property check. Here the predicate receives raw bytes and the user sets a hard attempt budget.
- [Tokio's length-delimited codec](https://docs.rs/tokio-util/latest/tokio_util/codec/struct.LengthDelimitedCodec.html) separates message framing from a particular transport.
- [Hypothesis](https://hypothesis.readthedocs.io/) emphasizes small reproducible failures. Keep the generator's sample vectors under test when changing its implementation.

The project is independent of upstream compiler development. No runtime, hosted service or package registry is required for the libraries.
