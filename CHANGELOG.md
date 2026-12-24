# Changelog

## 0.6.0 · Source preview

Start with the [native HTTP quickstart](examples/http-server#fresh-native-consumer).
It builds a separate Bazel application against the public Rattle targets with
proof checking enabled. For a Rust compatibility run with no database, use
`cargo run --locked --offline -p pack_db --example models` from the checkout.
Cargo does not check Rattle proofs. See [verification coverage](docs/verification.md)
for the distinction between contracts and runtime tests.

### Changes since 0.5.0

- [pack_db](crates/db) brings typed models, associations, queries, writes and
  migrations together. PostgreSQL support includes connection pooling, query
  cancellation, schema snapshots and rollback-only test transactions.
- [Notes](examples/notes) saves edits and revisions together. [Dispatch](examples/dispatch)
  scopes ticket updates to a project and distinguishes stale edits from missing records.
- [Stock reservations](examples/stock-service) combines the concurrent HTTP server,
  structured logging and PostgreSQL transactions. The separate [HTTP client](crates/http_client)
  sends requests to configured upstreams.

### Upgrading

Replace separate database dependencies with `pack_db` and update
[imports and Bazel targets](crates/db#moving-from-separate-database-packages).
The unversioned 0.5.0 SQL scripts have no migration history. Preserve existing
clusters and use a fresh sandbox. Read the [upgrade guide](docs/database-compatibility.md#upgrading-an-existing-project)
before running migrations.

Rattle Pack is independent of [upstream Rattle](https://github.com/anthropics/rattle),
an unmaintained research preview. Use trusted code and synthetic data in isolation.
These libraries are unsuitable for production.

### Reproduce the source archive

In a clean clone, set `REV` to the full release commit. Run these commands with
Git and `shasum` at the root of that clone. The uncompressed
tar uses the commit timestamp and a fixed permission mask. Its checksum applies
only to this archive. GitHub generates its own source downloads separately.

```sh
set -eu
mkdir release-artifacts
archive=rattle-pack-0.6.0.tar
git -c tar.umask=0002 archive --format=tar --prefix=rattle-pack-0.6.0/ \
  --output="release-artifacts/$archive" "${REV:?set REV to the release commit}^{commit}"
cd release-artifacts
shasum -a 256 "$archive" > "$archive.sha256"
```

To verify a download, place the archive and the supplied checksum together
and run `shasum -a 256 -c rattle-pack-0.6.0.tar.sha256` in that directory.
