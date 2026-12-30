# Opt-in typed SQLite INSERT

Provisional target //native/sqlite:pack_sqlite_typed exports TypedSqlite::open(path)
and insert<M: Model>(Insert<M>) -> Result<M,String>. It accepts plain validated
INSERT descriptors in the public schema, mapped to the opened file's main schema.
Inputs come from the existing model builder, not caller-created SQL/descriptors.
Omitted defaults and generated IDs use SQLite RETURNING. AFTER-trigger final-row
readback is not promised. Generic Binary reads/predicates, joins, preload, bulk and upsert
remain unsupported by this explicit slice; legacy Database dispatch is unchanged.

Both SQLite targets now share one sqlite_c image. The original shim is a byte-identical prefix plus two BLOB operations; its reviewed digest is the sole change among the original 107 proof inputs. The private driver includes the same implementation. Shared model sources and old ten Rust foreign contracts remain unchanged. The fresh consumer links both public SQLite packages and performs ordinary model reads alongside typed inserts, with a second independent verify process.

Local pinned3237 bodies/export/object/imports/link and real SQLite runtime passed
through adjusted module wiring. Actual Bazel package analysis and its full library
and consumer conditional verdict remain required; Bazel was unavailable locally.
No C or SQL semantics are claimed proved. The combined consumer declares twenty allowed premises: ten legacy operations,
eight typed-boundary operations, and two explicit BLOB operations.

The mandatory owner branch lane is sqlite/native-typed-* in Check. Its separate workflow reuses the package hard guard (12 GiB RAM, 16 GiB swap, 3900 seconds), authenticated model cache and no-cold-theorem monitoring. The canonical inner command is scripts/native-sqlite-typed-package. Missing or stale source/tree/inventory/coverage receipts and mismatched actual premises fail closed. The declared twenty-premise allowlist is not evidence a conditional verdict passed; hosted analysis and full proof remain pending.

The explicit find(table, mapped_key, value) operation reads one model using a
present non-Binary key. LIMIT 2 rejects duplicate matches; absent matches return
None. Ordered model formats require physical BLOB storage for Binary results.
It does not add shared generic execution hooks or enable Binary predicates.
The same consumer must check typed reads in its independent verify process.
