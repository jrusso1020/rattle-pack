# Opt-in native SQLite adapter

This isolated consumer target implements the shared pack_db Database/Session,
write, savepoint and migration interfaces against a real SQLite file. It is not
part of the default PostgreSQL or Cargo SQLite build. The implementation is copied
from native checkpoint 775dce7, with directory-path adjustments only. Public main
6cd45fb3 was the original shared-source manifest baseline. Its exact pinned bytes
in adapter/proof-inputs.json were reverified on b7a18e7; existing proof manifests
and the default proof closure are unchanged.

Consumer: adapter/main.rs. With the pinned hash-verified toolchain installed via
scripts/fetch-rattle, set RATTLE_HOME and run:

    python3 native/sqlite/adapter/verify_inputs.py
    python3 native/sqlite/adapter/run.py

The full target requires theorem generation, a conditional verdict with exactly ten
named foreign premises, and linked real-engine acceptance. The native-sqlite.yml workflow gates that complete sequence on path-filtered
same-repository owner PRs from sqlite/native-* branches to main,
with the repaired systemd hard 12GiB RAM/16GiB swap and 65-minute service guard.
No runtime-only fallback satisfies this gate. PR acceptance checks out and verifies
the immutable PR merge SHA with its matching product tree. Optional manual dispatch
accepts an exact reviewed SHA once the workflow is registered on the default branch.
The product gate was not run here.

Trusted foreign operations: ps_open, ps_close, ps_prepare, ps_bind, ps_step,
ps_copy, ps_finalize, ps_shape, ps_script, ps_in_transaction. C/SQLite, platform
runtime, linker and compiler backend remain trusted. Narrow length/ownership and
state-observation contracts do not prove SQL semantics. This target is opt-in
conditional native acceptance, not an unconditional proof of C or SQLite.
Caught-panic recovery remains unsupported by the pinned native runtime (SIGILL);
the explicit negative --panic-probe is not a passing acceptance case.

Focused local checks: strict C real SQLite suite, five resource-guard tests,
105-file proof-input manifest, pinned runtime-input compilation and linked engine
consumer. These runtime checks do not substitute for the complete hosted theorem
and verdict gate. No full theorem, hosted execution, release or remote write was
performed for this integration. PostgreSQL and Cargo SQLite source files remain
byte-for-byte unchanged. Existing required CI remains necessary before merge.

For reuse in a separate native consumer, stage adapter.rs, driver.rs and
boundary.rt as sibling modules and instantiate adapter::Sqlite::open(file), then
call the shared Database/Session traits, as main.rs and lifecycle.rs demonstrate.
This is an initial native opt-in source target, not a general packaged crate.
Runtime-inputs-only is diagnostic-only and cannot meet acceptance. Normalized
adapter/ABI/runner source equivalence to 775dce7 was checked; the current-main
public dependency closure is independently hashed rather than assumed identical
to the historical branch. The local linked consumer exited 0; no theorem verdict was generated.

## Independent source installation

From a pinned checkout, install a fresh self-contained source consumer:

    python3 native/sqlite/install-consumer.py /tmp/my-native-sqlite
    cd /tmp/my-native-sqlite
    RATTLE_HOME=/absolute/path/to/pinned/rattle python3 native/sqlite/adapter/run.py

The installer rejects existing destinations and verifies the audited input manifest
first. It vendors the entire stage script and shared dependency/proof closure;
no sibling checkout, symlink, Cargo download or repository Git metadata is needed
in the installed directory. SOURCE.json records upstream commit and every copied
file hash. The compiler installation and system SQLite library remain explicit
external prerequisites. This is source installation, not package publication.
The installed main.rs is the working shared Database/Session consumer: use it as
a template, replacing its model/operations for your application. Its Sqlite::open
file persists across independently opened sessions. Application modifications
require their own reviewed proof input inventory and complete conditional verdict;
the original acceptance verdict does not certify arbitrary consumer changes.
The runtime-inputs-only mode remains diagnostic and cannot satisfy the proof gate.
Installation requires a Git source checkout for provenance; this is validated
before output creation. The installed consumer itself requires no Git checkout.

Installation verifies the checked-in manifest and every vendored file against one
captured HEAD before creating output, then writes those captured bytes with Git
executable modes. Destination reservation is atomic and refuses existing paths
including dangling symlinks. The destination parent must exist. Install-only CI
runs test-install.py; only README/installer/install-test changes are excluded from
the native proof path trigger. Adapter, database, staging and proof workflow
changes retain their full native acceptance gate.
The install-only gate checks provenance and closure copying, not theorem proofs.
