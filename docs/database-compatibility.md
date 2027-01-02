# Choosing a database feature

Use [`pack_db`](../crates/db) for a Rattle application on a disposable PostgreSQL database. The default driver uses IPv4 loopback with trust authentication. Unix clients can use a [local mutual TLS proxy](database.md#postgresql-through-a-mutual-tls-proxy) for certificate authentication. Direct remote connections and passwords are unsupported. Keep real data and public traffic out of this setup.

Start with [Notes](../examples/notes/src/model.rs) to follow one record from validated input through a typed insert, a version check and an appended revision. Then read [Dispatch](../examples/dispatch/src/store.rs) to see a ticket scoped by project, a status change and a history entry committed together. Both applications declare relationships with `associations!` and keep HTTP policy outside the library.

## Coming from Ecto or Active Record

| Familiar operation | How to do it in `pack_db` | Boundary to plan for |
| --- | --- | --- |
| [Declare associations](https://hexdocs.pm/ecto/Ecto.Schema.html) | [Declare both directions](database.md#typed-writes-and-associations) with `has_many` or `has_one`. Load explicitly with `preload` or a join. | Record access never fetches related data. A [through relationship](database.md#many-to-many-reads) uses an explicit join model. |
| Build a child with [Ecto's `build_assoc`](https://hexdocs.pm/ecto/Ecto.html#build_assoc/3) or [Active Record's `collection.build`](https://guides.rubyonrails.org/association_basics.html) | [Build a typed insert](database.md#writing-through-a-has-many-association), set the writable fields and pass it to `tx.insert`. Notes uses `insert_with_key` for a revision. Dispatch uses `insert_by_key` for a ticket. | A loaded note supplies the owner ID and revision number. With only a project ID, Dispatch looks up the parent in the insert statement. A missing project returns `Ok(None)`. |
| [Cast associated changes](https://hexdocs.pm/ecto/Ecto.Changeset.html#cast_assoc/3) | Use [nested changesets](database.md#nested-changesets) for a parent and one bounded collection. | Omitted children stay in place. Enable unlink or delete explicitly. |
| [Protect an edit against concurrent changes](https://guides.rubyonrails.org/active_record_querying.html#optimistic-locking) | Declare [`#[lock_version]`](database.md#declaring-a-lock-version) on the model or choose the column per write with [`optimistic_lock`](https://ecto.hexdocs.pm/Ecto.Changeset.html#optimistic_lock/3) as in Ecto. Use [`update_checked` or `delete_checked`](database.md#checked-writes) to distinguish a stale version from a missing row. | A guarded miss uses a second statement to distinguish a visible conflict from a missing row. Keep visibility conditions in the key or `filter`. |
| [Insert a collection](https://hexdocs.pm/ecto/Ecto.Repo.html#c:insert_all/3) | Give [`insert_all`](database.md#bulk-writes) typed inserts. Choose `insert_all_returning` to decode returned records. | Each statement has 16 binding slots. Three bound fields per row fit five rows per statement. |
| [Reverse a schema change](https://guides.rubyonrails.org/active_record_migrations.html) | Supply the inverse with [`reversible_schema` or `with_down`](database.md#reverting-migrations). | The runner rejects a target that crosses a forward-only version. It never infers a destructive inverse. |
| [Build an index concurrently](https://hexdocs.pm/ecto_sql/Ecto.Migration.html#index/3) | Call [`create_index_concurrently` or `drop_index_concurrently`](database.md#concurrent-indexes) on the PostgreSQL client. | These operations share the migration lock and run outside version history. Inspect the catalog after a failure. |
| [Control connection demand](https://api.rubyonrails.org/classes/ActiveRecord/ConnectionAdapters/ConnectionPool.html) | Use [`PoolOptions`](database.md#connection-pooling) for capacity, checkout wait, queue size and idle retirement. | Each transaction owns a slot. Prepared statements are cleared on return by default. [Opt in to reuse across transactions](database.md#reusing-statements-across-transactions) per connection. |

A bounded read returns at most 64 rows and 64 fields per row. For example, requesting two children per parent fits 32 parents in [one preload](database.md#per-parent-limits). Use [keyset pages](database.md#keyset-pages-and-batch-reads) across transactions or [stream rows](database.md#streaming-inside-a-transaction) in one transaction for larger scans.

## Upgrading an existing project

**Installed from the `v0.5.0` SQL files?** Those scripts created roles and tables without recording a version in `public.pack_migrations`. Running `--migrate` on that schema fails at version 1. Leave the old cluster intact and run `scripts/showcase notes` or `scripts/showcase dispatch` for a fresh disposable cluster. These commands do not transfer existing rows. There is no automatic adoption path.

For an application using the [versioned runner](database.md#schema-migrations), choose the upgrade path by migration version. Notes and Dispatch have independent histories.

| Starting schema | Run with the new binary | Returning to the previous binary |
| --- | --- | --- |
| [Notes at version 5](../examples/notes/src/migrations/v0005.rs) with `revisions_by_version` | `--migrate` applies zero changes. The typed index declaration renders the same SQL already in the ledger. | Keep version 5. Both binaries can read and append revisions. |
| [Dispatch at version 4](../examples/dispatch/src/schema.rs) with `tickets_by_project_status` | In a disposable database dedicated to Dispatch, run `--migrate --from 4 --step 1`, then `--check-migrations`. [Version 5](../examples/dispatch/src/migrations/v0005.rs) installs `pg_trgm` and the title index. | Stop the service and use the **new** binary to run `--revert-to 4`. Confirm version 4 with `--migration-status` before switching back. The older migration runner rejects a version 5 ledger. |

If `pg_trgm` is already installed, Dispatch rejects version 5 and leaves the existing extension in place. Keep shared installations intact. Use a fresh sandbox for the example. Reversal also fails if another index depends on the extension. [Dispatch’s upgrade exercise](../examples/dispatch/README.md) covers this case.

When updating library consumers, check these source changes.

- [`has_many` updates](database.md#writing-through-a-has-many-association) now keep the child key passed to `update_by_key` fixed. If you need to renumber a child, build an explicit model update scoped by the old child key and every owner column.
- Prefer [`schema::Column::new`](database.md#typed-column-defaults) for typed DDL. Existing struct literals need `default: None` to preserve their behavior.
- Custom drivers that override [`Database::optional`](database.md#looking-up-one-parent) can use the default implementation or accept `query: impl OptionalQuery<Output = M>`. Ordinary `db.optional(query)` calls still work.
- The new `BuildError::VersionRequired` and `BuildError::NoLockVersion` variants affect exhaustive matches. Models opt into automatic locking with `#[lock_version]`. Existing fields named `version` keep their previous behavior without it.
- Review exhaustive matches on `schema::Change`, `schema::DefaultValue`, `schema::SchemaError` and `migration::MigrationError`. The PostgreSQL driver adds `PoolTimeout`, `PoolQueueFull` and `QueryCanceled`. [Schema export](database.md#restoring-a-postgresql-structure) through a Unix proxy reports `DumpError::RequiresLoopback`.

## Behavior without a direct equivalent

- **Multi-step relationships.** Use [explicit joins](database.md#joining-multiple-associations) for a path like activity → ticket → project. The declaration macro has no general [polymorphic association](https://guides.rubyonrails.org/association_basics.html#polymorphic-associations) that switches target tables by a type column.
- **Search.** Dispatch combines [escaped substring matching](database.md#text-search) with a trigram index. The query builder has no typed [full-text search](https://guides.rubyonrails.org/active_record_postgresql.html#full-text-search) operators for `tsvector` and `tsquery`.
- **Replica routing.** Pass the selected repository to the operation. The driver has no automatic [writer and replica switching](https://guides.rubyonrails.org/active_record_multiple_databases.html).

## PostgreSQL versions

| Environment | Evidence | Scope |
| --- | --- | --- |
| PostgreSQL 16.16 and 17.12 | Native Rattle binaries on [pinned images](../scripts/postgres-image) | The nine database examples covered concurrent migration installs, schema changes, typed fields, constraints, nested writes, lending, bulk operations, upserts, isolation and locks. [Notes](../scripts/notes) and [Dispatch](../scripts/dispatch) checked upgrades, structure restore, HTTP writes, conflicts and rollback. The [stock service](../examples/stock-service) checked concurrent writes and recovery after a database restart. |
| PostgreSQL 16.4 and 17.6 | Local release-mode Cargo builds of Notes and Dispatch with isolated loopback ports | Fresh and repeat installs, upgrade from populated version 1 to 5, reversal and reapplication of version 5, snapshot comparison, HTTP writes and reuse of the same session after a failed history insert. |
| PostgreSQL 16.4 and 17.6 | [Structure export and restore](database.md#restoring-a-postgresql-structure) with matching versions of `pg_dump` and `psql` | Restored Notes at version 4 and Dispatch at version 3 into separate empty clusters, upgraded to version 5 and wrote as the service role. Rejected a missing role, a nonempty target and an extension version mismatch. |
| PostgreSQL 16.4 and 17.6 | [Database examples](../crates/db/examples) built with Cargo in release mode, with independent SQL checks | Concurrent migrations, transaction callbacks, constraints, fields, lending, nested writes, isolation, locks and cancellation, upserts and bulk operations. |
| PostgreSQL 16.4 and 17.6 | [Unix proxy test](../scripts/test-mtls) with Cargo and stunnel 5.82 | Certificate checks, pooled inserts, cancellation and rollback. |

Run `scripts/showcase ci` for the default PostgreSQL 16 showcase. For PostgreSQL 17, use `PACK_POSTGRES_VERSION=17 scripts/showcase ci`. To check one behavior, replace `ci` with an example such as `locks` or `notes`. The [stock service](../examples/stock-service/README.md) runs separately. Compare snapshots using the same server version and settings as the database you target.

## Experimental portable adapters

Merged main now includes working experimental [SQLite](../experiments/sqlite/README.md)
and [MySQL](../experiments/mysql/README.md) adapters, public Cargo consumers and
conditional native package acceptance. The [portable guide](../examples/portable-db/README.md)
and [current scope matrix](../examples/portable-db/PARITY.md#current-merged-scope)
identify the accepted subsets. A prior v0.6.0 release already exists. The later verified merged acceptance batches
are not a new published release or a claim of production-complete engine parity.

| Status | Scope |
| --- | --- |
| Supported PostgreSQL path | The established PostgreSQL driver and application examples described above. |
| Experimental portable subsets | Bounded CRUD/scalars, specified association/join/preload shapes, nested atomic writes, owned optimistic updates and explicit typed Binary operations within each adapter's documented limits. |
| Engine-specific | PostgreSQL pools, streaming, isolation/locking and migration APIs; SQLite migration/savepoint behavior; MySQL savepoints require the explicit opt-in native target. |
| Unsupported portable equivalence | Named-target MySQL upsert, general multi-row RETURNING, arbitrary join/window expressions, MySQL atomic DDL migrations and unrestricted Binary dispatch through the legacy generic API. |

Native verdicts remain conditional on audited foreign contracts. Exact source,
cache, premise and runtime receipts and the existing resource limits remain part
of acceptance; a merged implementation alone does not establish an engine result.
