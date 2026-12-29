# Opt-in typed SQLite INSERT

Provisional target //native/sqlite:pack_sqlite_typed exports TypedSqlite::open(path)
and insert<M: Model>(Insert<M>) -> Result<M,String>. It accepts plain validated
INSERT descriptors in the public schema, mapped to the opened file's main schema.
Inputs come from the existing model builder, not caller-created SQL/descriptors.
Omitted defaults and generated IDs use SQLite RETURNING. AFTER-trigger final-row
readback is not promised. Binary reads/predicates, joins, preload, bulk and upsert
remain unsupported by this explicit slice; legacy Database dispatch is unchanged.

The old pack_sqlite target, old 107 proof-input files, and shared pack_db/model
sources are unchanged. The opt-in target owns its separate C image; do not combine
old/new SQLite C targets in one executable (duplicate symbols). Its fresh consumer
uses Python sqlite3 only for static setup and independent physical verification,
and links only pack_db, pack_sqlite_typed and checked std.

Local pinned3237 bodies/export/object/imports/link and real SQLite runtime passed
through adjusted module wiring. Actual Bazel package analysis and its full library
and consumer conditional verdict remain required; Bazel was unavailable locally.
No C or SQL semantics are claimed proved. Eight existing foreign contracts plus
two explicit BLOB contracts form the expected conditional consumer premise list.
