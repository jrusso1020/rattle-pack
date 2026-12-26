# Unverified native SQLite proof experiment

This branch is an experiment, not a supported native adapter or release. Its only
parent is public main 1ad1c813bc8113add39f15af3835503f280fe401. It contains necessary
reproducible native sources and no historical experiment commits or raw logs.

The workflow runs only on the repository owner's initial creation push of
`sqlite/native-proof-attempt-1`. Later pushes and reruns skip the proof job. Do not
delete/recreate the branch to retry, register this workflow on main, or open a PR
into main before a real verdict. Normal CI targets main pushes and PRs only, so
this branch push does not trigger the normal suite. All existing gates are unchanged.

## Audited inputs

`proof-inputs.json` records SHA-256 for 105 files: every file under src, specs,
proofs and lemmas for pack_db, pack_model and pack_pg_wire; scripts/stage and
scripts/fetch-rattle; and adapter.rs, driver.rs, boundary.rt, main.rs, lifecycle.rs,
shim.c, test.c and run.py. These files were compared byte-for-byte locally with
the accepted lifecycle checkpoint before creating this clean branch. The manifest
contains no dependency on that private history. The verifier checks both exact
scope and bytes, including rejection of extra staged native peer modules. Existing
files outside the experiment must equal the exact public main above. No compiled
input was sanitized or changed. Documentation and orchestration are separate.

The pinned compiler is Rattle 3237c1496, fetched through the existing hash-verified
script. The full bodies/export/object/imports/theorem/verdict sequence is retained,
followed by the linked real-engine consumer. There is no --unproved fallback.
The ten named foreign contracts remain ps_open, ps_close, ps_prepare, ps_bind,
ps_step, ps_copy, ps_finalize, ps_shape, ps_script and ps_in_transaction. C/SQLite
and the runtime remain trusted; a conditional verdict does not prove SQL semantics.
Caught-panic recovery is unsupported in the pinned runtime; the optional negative
panic probe terminates and is not part of the successful consumer path.

Package decomposition still requires a model theorem and library typing result
before dependent package composition. Generated interfaces/contracts do not supply
that evidence. The measured model theorem exceeded a 13 GiB guard, and direct
same-crate function theorem composition rejected duplicate global definitions.
This single larger, bounded measurement preserves every obligation rather than
claiming an unvalidated decomposition.

## Bounds and failure behavior

The standard free ubuntu-24.04 runner receives the existing 16 GiB swap allowance,
after disk checks. A dedicated nonroot systemd service has MemoryMax=12G,
MemorySwapMax=16G, RuntimeMaxSec=3900, TimeoutStopSec=10, KillMode=control-group,
MemoryOOMGroup=yes and OOMPolicy=kill. Compiler startup waits for an external gate
that verifies applied properties, leaf/visible ancestor limits and host headroom.
Unsupported systemd/cgroup layouts fail closed. No unbounded fallback exists.

The supervisor records memory/swap/peak/OOM telemetry. Reclaim and swapping within
the allocation are allowed; exhaustion, OOM, timeout, missing result, nonzero exit
or cancellation is incomplete failure. Cleanup stops the service before swapoff.
The 85-minute job timeout bounds setup, the 65-minute service and artifact upload.
Read-only contents permission, pinned actions and credential-free checkout are
used; no secrets, privileged external services or paid runner are requested.

## Local evidence and remaining boundary

Actionlint 1.7.7, five guard unit methods, shell/YAML checks, manifest verification,
negative digest/scope checks and git diff whitespace checks pass. The guard tests
cover success and OOM, deadline, nonzero exit, missing result and bad properties.
Actual transient systemd integration cannot run in this local container; it remains
unverified until the coordinated hosted attempt. No theorem, hosted job, push or
release was performed while preparing this branch. A cap or timeout is never pass.
