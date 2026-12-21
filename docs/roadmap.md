# Development priorities

One repository keeps public APIs, examples and proof checks together. Leaf crates use only the standard library. [pack_db](../crates/db) combines its model and PostgreSQL wire crates. [Applications](../examples) have their own manifests and build targets.

## Implemented through v0.5

| Area | Evidence |
| --- | --- |
| Seeded property testing | Functional contracts on byte, printable ASCII, signed and unsigned search, replay and local shrinking |
| Scripted I/O | Exact transfers, bounded schedule succession, ID replay and single-deletion minimization |
| Length-prefixed streams | Public decoder and partition proof, saved failure replay and 115,200 repaired combinations |
| HTTP/1.1 subset | Bounded head and body split proofs, concrete request grammar and error precedence, EOF classification and reference comparison |
| Local PostgreSQL | Nullable bindings, structured SQLSTATE errors, read-only queries and two-session transaction checks |
| Typed models | Typed filters, ordering, keyset pagination, batched associations and a driver interface across three [Dispatch](../examples/dispatch) models |
| Verification | [Proof scope](verification.md#functional-coverage), deliberate breakage, independent package builds and an external README consumer |

## Local development

Notes and Dispatch use one database dependency for typed models, [generated and insert-only fields](database.md#generated-and-insert-only-fields), [UUIDs](database.md#uuid-keys-and-relationships), [UTC timestamps](database.md#utc-timestamps), [associations and writes](database.md#typed-writes-and-associations), [typed joins](database.md#association-joins), [selected fields from each side](database.md#selecting-joined-fields), [multiple association joins](database.md#joining-multiple-associations), [grouped reports](database.md#grouping-joined-rows), [association filters](database.md#association-filters), [schema definitions and versioned migrations](database.md#schema-migrations).

[Notes](../examples/notes/src/model.rs) shares a [custom body type](database.md#custom-fields) across current notes and revisions. [Dispatch](../examples/dispatch/src/store.rs) uses [mapped enums](database.md#mapped-enums) for ticket status and priority. Run `scripts/showcase fields` for a standalone example of both patterns and [PostgreSQL arrays](database.md#postgresql-arrays).

Use the [example index](../README.md#building-a-database-backed-service) to run a single scenario, from a [loan form](../crates/db/examples/models.rs) with reusable [field rules](database.md#field-rules) to [concurrent schedule changes](../crates/db/examples/isolation.rs) under three [isolation levels](database.md#transaction-isolation).

The [database checklist](database-roadmap.md) tracks PostgreSQL capabilities and release gates. SQLite follows the PostgreSQL release, then MySQL.

## Next investigations

| Priority | Work | Exit check |
| --- | --- | --- |
| P1 | Extend [the data layer](database.md) | Page joined children per parent. Verify tie breaking, missing children, cursor continuity and agreement with bounded preloads. |
| P2 | Compose encoding with decoding | Prove that decoding a sequence of valid encoded payloads returns those payloads in order. |
| P2 | Explore authenticated database access | Evaluate a supported adapter, TLS, resource limits and cancellation before expanding past isolated examples. |

## Design references

- [Go testing/iotest](https://pkg.go.dev/testing/iotest) uses ordinary I/O interfaces so code under test needs no special hooks.
- [Rust proptest](https://docs.rs/proptest/) makes counterexample reduction a central part of a property check. Here the predicate receives raw bytes and the user sets a hard attempt budget.
- [Tokio's length-delimited codec](https://docs.rs/tokio-util/latest/tokio_util/codec/struct.LengthDelimitedCodec.html) separates message framing from a particular transport.
- [Hypothesis](https://hypothesis.readthedocs.io/) emphasizes small reproducible failures. Keep the generator's sample vectors under test when changing its implementation.

The project is independent of upstream compiler development. No runtime, hosted service or package registry is required for the libraries.
