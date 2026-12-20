# pack_check

Run repeatable property checks on byte slices. Return `true` when the property
holds and `false` to report a counterexample.

```rust
use pack_check::{check, replay, Config};

let config = Config::default();
if let Err(failure) = check(config, |bytes: &[u8]| bytes.len() < 2 || bytes[0] < 3) {
    let original = replay(config, failure.case).unwrap();
    assert_eq!(original, failure.original);
    println!("case {} shrank to {:?}", failure.case, failure.shrunk);
}
```

The defaults run up to 256 cases of up to 64 bytes with seed 0, then try up to
1,024 candidates if a case fails. Case 0 is always empty. Case 1 has the maximum
length. Subsequent cases can have any length from zero through the configured
maximum. Replay uses the same seed and maximum length and requires that the
configured case count include the reported index.

Shrinking tries contiguous deletions and smaller byte values. Every accepted
candidate still fails the property. The attempt budget bounds extra property
calls and the result is the smallest counterexample found within that search.
Set the budget to zero to report the original input directly. Use a
deterministic property for reproducible results.

Run the example from the workspace root with
`cargo run -p pack_check --example shrink`. It replays the failing input and
checks that shrinking finds `[3, 0]`.

## Byte assertions

Use `assert_bytes(expected, actual)` to get the first differing offset, the
expected and actual byte, and both lengths. A missing byte is represented by
`None`. Return that result from `check_bytes(config, property)` to keep the
mismatch for the **shrunk** case alongside the original case and replay settings.

```rust
use pack_check::{assert_bytes, check_bytes, replay, Config};

if let Err(report) = check_bytes(Config::default(), |input: &[u8]| {
    let returned = if input.len() < 2 { input } else { &input[..1] };
    assert_bytes(input, returned)
}) {
    let original = replay(report.config, report.failure.case).unwrap();
    assert_eq!(original, report.failure.original);
    println!("{:?}", report.mismatch);
}
```

## Integer and text cases

- `U64Range::new(min, max)` and `I64Range::new(min, max)` construct inclusive
  ranges and reject inverted bounds. Both check the range boundaries before
  seeded draws. Signed ranges that strictly contain zero also check zero.
  Shrinking searches toward the unsigned lower bound or the signed value
  nearest zero. The result depends on the predicate and budget.
- `check_text(config, property)` checks printable ASCII strings, including
  empty text and the configured maximum length. Shrinking deletes characters
  and searches smaller printable values.

Use the same range and `range.replay(config, case)` for integers or
`replay_text(config, case)` for text. The integer generators ignore
`Config::max_len`. The selected range is part of their replay settings.

## Rattle contracts

The [executed Rattle implementations](src/verified.rt) use the same seeded
case functions for checking and replay. Their contracts specify the exact
generated case, acceptance of case indices in range, an all-passing prefix
before a failure, and exhaustion when every case passes. The signed path
uses an order-preserving conversion with a proved inverse across all `i64`
values. A reported original and its shrunk value both fail the property.
Shrinking respects the attempt budget. When budget remains, byte
and text shrinking have ruled out every single deletion and smaller value at
one position. Integer shrinking either reaches its target or finds a failing
value with a passing neighbor on the target side. These guarantees describe
local stopping points for arbitrary predicates.

The proofs are stated against the callback's `Fn` postcondition. Use a
deterministic predicate whose return value expresses the property being
checked. Predicate termination is a requirement for total execution. The
Rust tests pin the published replay vectors and exercise the same executable
code through a mechanically checked compatibility projection.
