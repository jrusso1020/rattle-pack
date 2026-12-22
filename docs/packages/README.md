# Package documentation pilot

Start at the generated **pack_http_server** package page. This pilot is local only
and pins package source to merge `625db5ee3c708a4fd07b05e54f0f7d15cf71b887`.

From this docs checkout, with Python 3, stable Rust (`cargo`, `rustdoc`) and a native
linker already on PATH:

```sh
python3 scripts/package-docs.py
python3 scripts/check-package-docs.py
python3 -m http.server 8765 --bind 127.0.0.1 --directory target/package-docs
```

Open <http://127.0.0.1:8765/>. Ctrl-C stops the preview. Output is ignored under
`target/package-docs`; rebuilding refreshes the page, included example and API.
No public deployment or package publication is involved.

For a fresh Rust compatibility consumer plus actual socket acceptance:

```sh
python3 scripts/docs-reader.py target/my-reader
target/my-reader/target/debug/docs-reader 8080
```

For native Rattle, follow the [original fresh Bazel consumer guide](../../examples/http-server/README.md#fresh-native-consumer),
which is included in the generated page. Use the pinned Linux x86-64/AVX2, Bazel
9.3.1, GCC and Rattle 3237c1496 environment from [verification](../verification.md).
To repeat the tested isolated native quickstart with the existing compiler and Docker
prerequisites (including a suitable Docker context and mounted scratch path if needed):

```sh
RATTLE_TOOLS=/path/to/rattle-x86_64-linux scripts/http-serving quickstart
```

This builds with `rattle-run --proved` and exercises the real executable through
synthetic loopback without publishing host ports. It installs no tooling.

[Benchmark, priorities and acceptance evidence](../plans/2026-12-20-package-docs.md) ·
[Package page source](http-server.md). The page template includes the existing guide
and complete main at build time. Edit those originals for app changes; do not create a
second snippet. The builder refuses package/example drift from its pinned source SHA;
review and update the pin when adopting a newer source revision.

## Structured logging

Run `python3 scripts/package-docs.py log` and open
`target/package-docs/log/index.html` for the quickstart, runnable source and
linked API. This standalone page follows the current checkout.
