# HTTP grammar, associations and Dispatch on the web

Tier 3 design and implementation plan reviewed before code changes. Worktree feat/dispatch-web starts clean at e0faebd, tagged v0.4.0. The workspace lifecycle and design playbook apply. Baseline scripts/check passed. No existing browser UI or project brand assets. The CLI and service already handle optimistic writes, paging and history. Current HTTP proofs leave a head decision open and typed models require fixed SQL. Preserve all existing public operations and the six independent library packages.

## Evidence and boundaries

Follow [Rattle's guide](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/GUIDE.md), [RFC 9112](https://www.rfc-editor.org/rfc/rfc9112.html), [PostgreSQL table expressions](https://www.postgresql.org/docs/16/queries-table-expressions.html), [Ecto queries](https://hexdocs.pm/ecto/Ecto.Query.html), [Active Record associations](https://guides.rubyonrails.org/association_basics.html) and [browser fetch metadata](https://developer.mozilla.org/en-US/docs/Web/HTTP/Guides/Fetch_metadata). This is a local research preview for synthetic data. Production deployment, public listeners, authentication, external analytics and full RFC feature expansion are excluded.

## Goal and definition of done

1. Check the complete documented HTTP request grammar against an explicit AnTT specification on executed code, including request-line, method and target, header names and values, Host and port, body length, connection tokens, unsupported headers, malformed input, error precedence and framing. Connect the decision to public push. Split ownership between atoms and head composition. Preserve compatibility and require negative proof controls beyond the current oracle check.
2. In pack_model add model-specific typed columns, filters, ordering, bounds and bindings. Provide explicit association loading with checked foreign keys. Use the new operations in Dispatch against PostgreSQL. Preserve separate library use and validate mismatches, pagination, invalid identifiers, hostile values and malformed results.
3. Build an interactive browser experience for the real Dispatch service under examples/dispatch. Complete the design protocol before visual implementation. Support project switching and creation, ticket creation and moves, filtered boards, conflicts, history and framed export. Test keyboard and mobile behavior, errors, empty results, loading and stale writes. Keep console and guided tour working.
4. Check projection, format, Clippy, unit, isolated library, linked proof, mutation and separate-package gates. Validate the UI with live browser interactions on synthetic data. Review whole diff, document actual guarantees and limitations and record evidence before source preview. Retain v0.4.0 for rollback.

## Adversarial review

Do not substitute assertions or unconstrained grammar witnesses for functional checks. Keep existing limits and independent corpus. A widened SQL interface risks accidental text interpolation. Keep handwritten commands static, accept generated reads through a distinct interface, use only validated identifiers, bound user values, explicit order and caps. Never silently drop an association mismatch. Exercise two real projects. Keep the browser outside the database namespace. Bind the local development bridge only to IPv4 loopback, serve an allowlist of files and API methods, require the expected host and same-origin writes, keep browser input out of shell commands, cap bytes, use text-only rendering and no remote assets. Keep the database and Rattle service on private loopback with no published Docker ports. No automatic replay of writes. Verify teardown and use only synthetic fixtures. No personal data, secrets or public hosting.

## Gate log
