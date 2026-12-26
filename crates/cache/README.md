# pack_cache

Cache small, public read results in one process. Cargo and native Rattle
compile the same handwritten source, including the mutex and clock.

```sh
cargo test --locked --offline -p pack_cache
cargo run --locked --offline -p pack_cache --example catalog
```

The [catalog example](examples/catalog.rs) reads a file on a miss, serves a
hit, then invalidates after a change. Only successful reads populate the
cache. A missing file still returns an I/O error. An oversized read can
succeed without being stored.

## Native consumer

With the [pinned Rattle tools](../../docs/verification.md#rattle-on-linux)
on PATH, run from the repository root

```sh
work=$(mktemp -d)
scripts/stage "$work/cache_policy" crates/cache/examples/cache_policy.rs cache
rattle-run --proved --threads 3 "$work/cache_policy"
```

The separate Bazel consumer is `//crates/cache:cache_policy`. It depends on
`//crates/cache:pack_cache` and std. The [same program](examples/cache_policy.rs)
exercises LRU, both budgets, exact expiry, invalidation and a worker write.
These are runtime assertions. There are no cache-specific formal contracts,
axioms or foreign bindings. Synchronization and time rely on the target
standard library. Supply a monotonic, non-reentrant clock for deterministic tests.

## Cargo dependency

For a sibling Cargo project next to a checkout named rattle-pack, add

```toml
[dependencies]
pack_cache = { path = "../rattle-pack/crates/cache" }
```

## Choosing limits

`Cache::new(128, 262144, Duration::from_secs(30))` retains up to 128 entries
and 256 KiB of combined UTF-8 keys and raw values. Both limits apply even
for empty keys or values. These budgets exclude allocator and queue overhead,
source reads and copies returned to callers. All three arguments must be positive.

- A hit returns an owned copy and updates recency. At or after the write
  TTL, a lookup removes the expired entry and returns the same `Ok(None)`
  as an absent key. Tests can supply a monotonic clock with `with_clock`.
- A successful put restarts expiry. It removes expired entries, then evicts
  least recently used entries until the new pair fits. A rejected put
  returns `Error::TooLarge` and leaves the previous value intact.
- Use `delete` after a committed change or `clear` to flush this instance.
  Separate processes have independent caches. Include every dimension
  that changes a result in its key.

Operations scan up to the configured entry count under one mutex. On Cargo, a
poisoned lock yields `Error::Poisoned`. The pinned Rattle mutex returns
success on acquisition and provides no poisoning signal. Keep loads outside
the lock. Concurrent misses
may duplicate work and a load started before invalidation may repopulate stale
data. Use a source revision in the key or bypass caching when that matters.
