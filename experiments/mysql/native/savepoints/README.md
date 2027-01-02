# Explicit savepoint feature

Select `//experiments/mysql/native/savepoints:pack_mysql_native` instead of the
default library. Both targets retain crate name `pack_mysql_native`; consumers
must not link both variants. The target sets pinned `crate_features = ["savepoints"]`.
Cargo uses `pack_mysql_client` with `features = ["savepoints"]`.

The audit checkpoint (Library `libfile_d8d8851b7174819198339c6826e91781`,
SHA256 `6060b766a02e681fd55c01abcefe8374a34b0008f2f425455d4b0ee448d657b0`)
records ten independently compiled diagnostic
roots, compiler SHA256 and every staged source hash. It was captured from the
862aa70 predecessor plus the corrective working sources identified by those hashes.
Default diagnostics passed no feature flag; the nested diagnostic passed the
recorded `--feature inventory_nested/savepoints`. Bodies, object export and foreign
imports used the pinned toolchain step argument files, with normal stage substitutions.
The pinned Bazel rule translates `crate_features` to `--feature CRATE/savepoints`.

Eight default ordinary roots retain nine C imports, default mixed typed retains
twelve C symbols, and opt-in nested has ten. This establishes symbol isolation,
not the complete qualified conditional-verdict axiom set. Bazel analysis, actual
MySQL recovery/loss runtime, full conditional verdict and unchanged aggregate
budget fit remain pending. Old default allowlists were not widened.

The default session state is the original post-P22 boolean poison flag; Rc,
scope counters, marks and taint exist only with the feature. The later state-only
correction was checked separately with default CRUD and opt-in nested object
builds, plus a compile-time Send check of the default native field declaration.
The Library inventory is a historical checkpoint, not a production gate input.
