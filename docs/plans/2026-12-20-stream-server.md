# Stream proofs and a database-backed HTTP service

Tier 3. Reviewed before product changes. Source preview only. The isolated worktree feat/stream-server starts at the clean public v0.2.0 commit 8080819. scripts/check passed. The previous release proves individual byte operations. The [roadmap](../roadmap.md) requires composition, a second protocol and a reference for HTTP framing. Follow the workspace lifecycle and preserve the existing public APIs and saved failure vectors.

## Primary sources and assumptions

Use the pinned [Rattle guide](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/GUIDE.md), its std/net/tcp.rt, [HTTP/1.1](https://www.rfc-editor.org/rfc/rfc9112.html), [PostgreSQL messages](https://www.postgresql.org/docs/current/protocol-message-formats.html), [Ecto changesets](https://hexdocs.pm/ecto/Ecto.Changeset.html) and [Active Record](https://guides.rubyonrails.org/active_record_basics.html). The Rattle standard library implements TCP. Validate actual sockets and database operations with proof-enabled Linux binaries. Use local disposable PostgreSQL for relational queries without FFI or installing database software on the host.

## Delivery and test gates

1. Frame owner. Put the decoder traversal on a functional contract. Prove the result for every chunk, caller output, possible rejection and EOF against a byte-sequence specification. Check an append law for arbitrary partitioning, including empty chunks, through AnTT. Preserve sticky errors and bounds.
2. Check owner. Prove production first-failure/exhaustion, generated case selection and replay correspondence, shrinking and budget behavior for byte/text and integer search. State predicate assumptions explicitly. For nonmonotone predicates specify the actual search, never claim global minimum. Coordinator handles exhaustive schedule enumeration, valid replay and single-removal minimization. Validate full loops and negative changes, not just arithmetic kernels.
3. HTTP owner. Add a standalone HTTP/1.1 request parser, response writer, precise grammar and functional contracts. Exercise bounded, fragmented heads/bodies and persistent requests, ambiguous framing, malformed/unsupported input and EOF. Coordinator runs independent reference and fault corpus tests.
4. Coordinator. Write database library plan, then build a real local server with typed model, explicit validation, repository and parameterized query adapter. Test through real TCP against an ephemeral local DB, including creation, retrieval after reconnect, invalid data, missing rows, repeated requests, failed DB connections and framing errors. Verify database rows independently. No private data or third party writes.
5. Review full diff, exercise native and Cargo gates, caller and mutation controls in CI, check clean install and publish source preview only after green gates. Record evidence and any changes below and in release notes. Revert offending changes or use v0.2.0 for rollback.

## Pre-implementation challenge

A separate mathematical model alone can drift. Attach contracts to executed code and use checked inductive proofs and exact failure controls. No new axioms or unproved fallbacks. Preserve Cargo compatibility mechanically. Keep boundaries explicit for allocation failures and arbitrary user closures. Enumeration must avoid powers in machine arithmetic. Reject ambiguous requests, oversized messages and invalid data before querying. Keep SQL fixed and bind data separately. Cap wire lengths, messages and waits. Use only disposable synthetic data and an isolated loopback environment for development authentication. Never deploy this experimental toolchain or expose a trust-auth database to the network. Keep database clients, persistent connections and responses bounded. TLS, production authentication, a generalized ORM, public hosting and production migrations are outside this prototype. No external dependencies in library targets.

## Evidence
