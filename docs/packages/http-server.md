# pack_http_server

**Native Rattle source preview · 625db5ee3c708a4fd07b05e54f0f7d15cf71b887**

[Install](#install) · [Quickstart](#quickstart) · [API reference](#api-reference) ·
[Evidence and limits](#evidence-and-limits) · [Rebuild](#rebuild)

Small HTTP/1.1 handlers, named routes, explicit middleware and bounded sequential or owned-worker
loopback serving over `pack_http`. No framework or database dependency.

## Install

This is a **source preview**, not an installable 0.5.0 server release. The
[v0.5.0 prerelease](https://github.com/jrusso1020/rattle-pack/releases/tag/v0.5.0)
points to `545c350be5562384cc9f0aafa4405402994d2eb9` and does not include this crate.
The crate's manifest version alone does not establish availability.

On x86-64 Linux with AVX2, use the pinned Rattle compiler
`3237c1496bb7566637d2bacf51c67d8c984d4e56`, Bazel 9.3.1 and GCC.
[Toolchain installation, recorded std-library evidence and trust assumptions]({{source}}/docs/verification.md#rattle-on-linux).
This pilot installs no global tooling. Clone the source explicitly:

```sh
git clone https://github.com/jrusso1020/rattle-pack.git rattle-pack-preview
cd rattle-pack-preview
git checkout --detach 625db5ee3c708a4fd07b05e54f0f7d15cf71b887
export PACK="$PWD"
export RATTLE=/absolute/path/to/upstream/rattle
```

The native dependency is `@rattle_pack//crates/http_server:pack_http_server` with
`@rattle_pack//crates/http:pack_http` and `@rattle//library/std`. The consumer's
`--override_module=rattle_pack="$PACK"` selects the pinned checkout, overriding the
historical 0.5.0 module label. This is local Bazel source consumption, not Cargo or
registry installation. The real app imports `use pack_http_server::{...};`.

## Quickstart

The following guide is included from the existing native quickstart at build time.
Its executable source is shown below without a separately maintained snippet.

{{quickstart}}

### Complete app source

[Open the tested native example source]({{source}}/examples/http-server/src/main.rs).

{{example}}

## API reference

[Open generated Rust-compat API reference](api/pack_http_server/index.html) ·
[Parser reference](api/pack_http/index.html) ·
[All server symbols](api/pack_http_server/all.html)

**Rust compatibility only:** generated signatures, traits, implementations, source
links and symbol search use the default `rust-compat` feature. They document the
compatibility view, not AnTT contracts or a native proof report. Use rustdoc's search
box for `Dispatcher`, `HandlerFn`, `Response`, `ServerLimits` or `Shutdown`.
[Native API source]({{source}}/crates/http_server/src/lib.rs) and
[serving source]({{source}}/crates/http_server/src/serving.rs) are authoritative.
[Detailed routing, middleware and serving semantics]({{source}}/crates/http_server/README.md).

## Evidence and limits

| Category | What the evidence supports | Source |
| --- | --- | --- |
| Proved parser operations | Bounded head scan, byte conservation, split laws, body accounting, grammar decisions, sticky rejection and EOF under stated contracts. Normal-return allocation assumptions apply. | [Parser implementation]({{source}}/crates/http/src/verified.rt), [grammar]({{source}}/crates/http/specs/GrammarHead.antt), [stream model]({{source}}/crates/http/specs/Lib.antt), [coverage and assumptions]({{source}}/docs/verification.md#functional-coverage) |
| Tested server behavior | Routing, raw params, middleware, recovery, HEAD/Allow encoding, short I/O, loopback limits and cooperative shutdown. These runtime checks are not functional server postconditions. | [Server tests]({{source}}/crates/http_server/src/tests.rs), [serving tests]({{source}}/crates/http_server/src/serving/tests.rs), [socket acceptance]({{source}}/scripts/test-http-quickstart.py) |
| Recorded native checkpoint | Integrated native gate and independent Bazel consumer passed before merge; unchanged source/build inputs reuse that evidence. No new full native gate is claimed for this docs pilot. | [Recorded checkpoint]({{source}}/docs/plans/2026-12-20-http-app.md#integrated-validation-checkpoint) |
| Out of scope | Production transport, TLS, upgrades, streaming, HTTP/2 and hard cancellation. Parser proofs do not establish these or server correctness. | [Scope and limits]({{source}}/crates/http_server/README.md#evidence-and-scope) |

The quickstart defaults are 8192-byte heads, 256-byte request/response bodies,
16 requests per connection, 16 connections, five-second per-operation timeouts and
ten-millisecond accept polling. Params remain raw; JSON helpers label bytes rather
than validate or serialize JSON. Opt-in bounded query/typed-body helpers, mounted
routes and elapsed deadlines are available. The complete quickstart adds a typed
JSON decoder using the existing library, request correlation and optional owned workers.
Arbitrary handlers must terminate themselves.

## Rebuild

In the docs pilot checkout, with Python 3 and stable Rust (`cargo`, `rustdoc`, a native
linker) on PATH, no extra Python packages are required:

```sh
python3 scripts/package-docs.py
python3 scripts/check-package-docs.py
python3 -m http.server 8765 --bind 127.0.0.1 --directory target/package-docs
# Open http://127.0.0.1:8765/
```

The builder uses `--locked --offline`, fails on rustdoc warnings, includes the current
quickstart guide and source, and writes only ignored `target/` artifacts. Refresh
both the reviewed SHA and release status before adapting this pilot to a new revision.
[Pilot plan, benchmark and validation](plan.html).

To repeat the fresh reader check, choose a new destination:

```sh
# Rust compatibility build and actual socket acceptance:
python3 scripts/docs-reader.py target/my-reader
```

The Rust-compat reader command copies the tested app into a new directory, compiles
using public dependencies and runs the existing socket harness. An existing destination
is rejected. For native Rattle, use the fresh Bazel consumer commands in
[Quickstart](#fresh-native-consumer), or repeat the tested isolated native entry point
with the existing pinned compiler and Docker prerequisites:

```sh
RATTLE_TOOLS=/path/to/rattle-x86_64-linux scripts/http-serving quickstart
```

This native entry point builds with `rattle-run --proved` and runs the real socket
harness on synthetic loopback. It installs no tooling and publishes no host ports.
