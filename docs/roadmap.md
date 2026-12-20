# Development priorities

One repository keeps public APIs, examples and proof checks together. All five libraries depend only on the standard library. [Applications](../examples) have their own manifests and build targets.

## Implemented through v0.3

| Area | Evidence |
| --- | --- |
| Seeded property testing | Functional contracts on byte, printable ASCII, signed and unsigned search, replay and local shrinking |
| Scripted I/O | Exact transfers, bounded schedule succession, ID replay and single-deletion minimization |
| Length-prefixed streams | Public decoder and partition proof, saved failure replay and 115,200 repaired combinations |
| HTTP/1.1 subset | Bounded parser, response writer, independent reference, fragmented pipelines and fault schedules |
| Local PostgreSQL | Bound parameter queries, typed example model, changeset and [real server](../examples/notes) on isolated loopback |
| Verification | [Proof scope](verification.md#functional-coverage), deliberate breakage, independent package builds and an external README consumer |

## Next investigations

| Priority | Work | Exit check |
| --- | --- | --- |
| P1 | Prove HTTP message boundaries | Relate the streaming parser to the written subset including malformed input, EOF and the unconsumed next request. |
| P1 | Extend [the data layer](database.md) | Build a second model, test constraint errors and transactions against disposable PostgreSQL, then extract shared repository operations. |
| P2 | Compose encoding with decoding | Prove that decoding a sequence of valid encoded payloads returns those payloads in order. |
| P2 | Explore authenticated database access | Evaluate a supported adapter, TLS, resource limits and cancellation before expanding past isolated examples. |

## Design references

- [Go testing/iotest](https://pkg.go.dev/testing/iotest) uses ordinary I/O interfaces so code under test needs no special hooks.
- [Rust proptest](https://docs.rs/proptest/) makes counterexample reduction a central part of a property check. Here the predicate receives raw bytes and the user sets a hard attempt budget.
- [Tokio's length-delimited codec](https://docs.rs/tokio-util/latest/tokio_util/codec/struct.LengthDelimitedCodec.html) separates message framing from a particular transport.
- [Hypothesis](https://hypothesis.readthedocs.io/) emphasizes small reproducible failures. Keep the generator's sample vectors under test when changing its implementation.

The project is independent of upstream compiler development. No runtime, hosted service or package registry is required for the libraries.
