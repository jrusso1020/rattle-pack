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
