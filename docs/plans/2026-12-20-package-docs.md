# Package documentation pilot

Status: Essential pilot implemented and validated locally. Risk tier 2. No publication.

Baseline: separate clean clone `rattle-pack-docs-pilot`, public main at
`625db5ee3c708a4fd07b05e54f0f7d15cf71b887`; merge is its own ancestor.
Existing main, HTTP and DB worktrees are untouched.

## Primary-source benchmark

| System | Discovery and search | Versions and source | Symbol reference | Runnable examples and maintenance |
| --- | --- | --- | --- | --- |
| [Go pkg.go.dev](https://pkg.go.dev/net/http), [go doc](https://go.dev/doc/comment) | Package/symbol search, package overview and index | Version selector, source files and declaration links | Source comments appear in CLI, editor and web docs | [Example functions](https://go.dev/blog/examples) live in `_test.go`; `go test` compiles them and checks declared output. One source serves reference and tests. |
| [docs.rs](https://docs.rs/about), [rustdoc](https://docs.rs/serde/latest/serde/) | Crate discovery, local symbol search, item sidebar | Registry versions, build status and source links | Generated signatures, implementations, traits and cross-links | [Doctests](https://doc.rust-lang.org/rustdoc/write-documentation/documentation-tests.html) compile/run fenced examples; assertions test behavior. `cargo doc` is local; docs.rs builds published crates. Hosting does not establish that doctests passed. |
| [HexDocs / ExDoc](https://hexdocs.pm/ex_doc/readme.html) | Full-text search, module groups, guides, autocomplete | HexDocs version dropdown and source per entity | Functions/types/callbacks plus guides | ExDoc generates from project docs; [ExUnit doctests](https://hexdocs.pm/ex_unit/ExUnit.DocTest.html) execute `iex>` examples. Authors own example assertions and release configuration. |

Decision: adopt source-derived references and executable examples first. A polished
registry/search service cannot compensate for an installation path that fails.
Rust compatibility output must never masquerade as native Rattle proof documentation.

## Essentials and acceptance

1. One reproducible local package page identifies the exact preview SHA and native
   toolchain; one command builds it without a documentation framework dependency.
2. Native installation uses a SHA-pinned checkout plus public Bazel library targets,
   with a real `use pack_http_server` import. No registry/version claim from manifests.
3. Fresh small app copies the existing tested main and consumer files. Native and
   Rust compatibility flows are labeled separately; the existing socket harness tests
   health, raw params, HEAD, 404/405, errors, middleware and shutdown.
4. Rustdoc generates searchable API signatures and source links. Every API page has
   a compatibility warning and a return link to the package page.
5. Page separates proved parser contracts, tested server behavior and out-of-scope
   production features, linking exact source/evidence at the merge SHA.
6. Local checker follows generated HTML links/anchors and verifies key navigation,
   imported symbols and embedded source. Reader flow builds/runs an independent app.

Nice-to-haves: more symbol-level runnable examples, package catalog, full-text guide
search, a native contract inventory and mobile polish. Defer hosted registry/index,
version switcher, automated release ingestion, analytics, playground and new CI gates.
Measure pilot success by zero broken local navigation links, successful clean build,
matching embedded quickstart source, and existing socket acceptance on a fresh app.

## Plan review before implementation

- v0.5.0 manifests are not release evidence: GitHub releases and tag trees were checked;
  v0.5.0 is a prerelease at 545c350 and contains no http_server directory. Use merge SHA.
- Avoid snippet drift: embed/copy the existing quickstart and consumer build files.
- Avoid proof inflation: source-linked parser contracts do not prove server behavior.
- Rust toolchain is not on PATH: reuse existing local runtime, document prerequisites.
- Keep generated files under ignored target; fail on generation errors. No new heavy
  native/full-workspace gate; reuse recorded integrated native evidence where unchanged.
- Rollback is deletion of this separate clone. No external writes or host changes.

## Validation log

- PASS: `python3 scripts/package-docs.py` with installed stable Rust 1.100.1,
  `--locked --offline` and `RUSTDOCFLAGS=-D warnings`. No new library dependencies.
- PASS: `python3 scripts/check-package-docs.py`: 64 HTML pages, 4,202 local
  links/assets/anchors, 16 SHA-pinned source links and Markdown heading targets.
  Included app source equals the original file; API pages all carry compatibility labels.
- PASS: `python3 scripts/docs-reader.py target/fresh-reader`: independently compiled
  Rust compatibility consumer, exact copied main, two public path dependencies; actual
  socket harness checked health JSON, raw named params, middleware, 404/405 Allow,
  HEAD pipeline, recovery, stop, listener release and no post-stop dispatch.
- PASS: existing-destination negative check rejected `target/fresh-reader` without
  overwriting it. The convenience helper creates no app unless its destination is new.
- PASS: `scripts/http-serving quickstart` with the existing pinned compiler, existing
  isolated Docker context and mounted scratch directory. Native `rattle-run --proved`
  build and the same socket harness passed; no database or host ports. Local output:
  `target/native-quickstart.log`. This is runtime acceptance, not new server contracts.
- PASS: browser navigation from the HTTP-served guide to the generated reference,
  search for Dispatcher (one named result), symbol page, source view and back to guide.
- PASS: package/example/native-consumer inputs are byte-identical to the pinned merge
  (the builder enforces this). Existing integrated native/Bazel consumer evidence at
  `docs/plans/2026-12-20-http-app.md#integrated-validation-checkpoint` is reused.

## Final implementation review

Corrected rustdoc help/settings links by adding a top-level API index. The checker
understands rustdoc's encoded generic-implementation IDs and source-line ranges,
while still checking their real targets. Banner return links account for source-page
depth. The builder fails on source drift rather than silently labeling newer code with
an old SHA. Guide and app content are embedded from originals, avoiding snippet drift.
All mutations are confined to the separate docs clone and disposable build outputs.
No package implementation, CI gate, toolchain or host configuration changed.

## Remaining verification limits

The full native/Bazel/workspace gates were intentionally not repeated. The unexecuted
native convenience wrapper was removed before handoff. Public native instructions use
the freshly tested `scripts/http-serving quickstart` and the unchanged independent
Bazel consumer guide backed by recorded evidence. No fresh upstream standard-library proofs are claimed. Third-party
reference sites were inspected; every external standard-library API link was not
HTTP-probed. Hosted deployment, registry uploads and production readiness are outside
this local pilot. No push, PR, release, tag or external outreach occurred.

## Open and run

See `docs/packages/README.md`. From this clone with Python 3, cargo and rustdoc on PATH:

```sh
python3 scripts/package-docs.py
python3 scripts/check-package-docs.py
python3 -m http.server 8765 --bind 127.0.0.1 --directory target/package-docs
# Open http://127.0.0.1:8765/
```

Choose a new destination for `python3 scripts/docs-reader.py target/my-reader`.
Run `target/my-reader/target/debug/docs-reader 8080` to explore with the guide's curl
requests. The original native installation/import/consumer commands are included in
the generated guide, with the source pin and recorded-evidence assumptions explicit.

## Handoff refinement

Reviewed decision: remove the unexecuted native convenience wrapper. Keep the tested
native `scripts/http-serving quickstart` entry point and original independent Bazel
consumer guide. The fresh reader helper is exclusively a Rust compatibility check.
Normal prerequisites remain Python 3, supported stable Rust and a native linker on
PATH; verification may select an already installed local runtime without installing
or changing global tooling. Rebuild, check links, repeat the fresh reader flow and
browser navigation, inspect the complete staged diff, then save one local docs commit.


Final handoff validation passed after removing native helper mode: rebuilt guide/API,
64 HTML pages, 4,202 local links/assets/anchors and 16 pinned source links; a second
fresh Rust-compat reader passed the complete synthetic socket harness. Browser reload
confirmed the revised native entry point, API search for Dispatcher and return to the
guide. The final source diff contains no private absolute paths or generated artifacts.
Only verification selected a pre-existing local Rust runtime through process-local
environment variables; this is not a prerequisite or part of the portable instructions.
