# pack_model

Validate writable fields, decode raw database rows and describe typed queries.
The library uses only the Rattle or Rust standard library.

- `Id` accepts positive signed 64-bit identities written in canonical decimal.
  It rejects signs, whitespace, leading zeroes and overflow.
- `Text` keeps nonblank printable ASCII exactly as provided, including
  punctuation and leading or trailing spaces. Its byte limit is chosen by
  the caller. Empty, oversized, nonprintable and all-space fields get distinct
  validation codes.
- `Changeset<T>` is a validated application write or a list of field errors.
  Use a write type that contains just the fields the caller can set.
- `Row` checks the expected field count. Its getters distinguish a missing
  column, SQL NULL, empty bytes and values that cannot form the requested type.
  Implement `Model::from_row` for the matching record.
- `Query<M>` pairs a fixed statement with ordered bindings, a return model and
  a result cap. The repository executes the statement and enforces that cap.
  `PageLimit` admits 1–64. The caller uses an explicit SQL limit for lists.

The application controls schema, statements and placeholder positions. Keep
request values in `Param` bindings. `Query::fetch` passes the statement,
separate text bindings and count limit to an adapter closure. It checks the
returned count before decoding and reports adapter, count and indexed row
errors separately. A single-row query may return an empty result.

Run the standalone row and binding example with
`cargo run -p pack_model --example typed_query`.

The [executed contracts](src/verified.rt) specify canonical decimal parsing and
its exact value, text classification and byte preservation, indexing with
distinct missing and NULL results, and the admissible page size. Database
execution and consistency depend on the application and repository adapter.
