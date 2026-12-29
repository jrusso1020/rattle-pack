# Private explicit SQLite BLOB driver

This isolated experiment does not enable Binary in public Database/Session/models.
Shared query, predicate, write and adapter files remain byte-identical to main706a5a65.
The existing native ten-premise acceptance remains unchanged. No old manifest scope
or public proof gate is widened. blob_shim.c includes the unchanged old shim and adds
two explicit raw operations; no prefix determines whether data is text or binary.

Run with the pinned3237 distribution:

    RATTLE_HOME=/path/to/rattle python3 native/sqlite/blob-driver/run.py --full-proof

--runtime-only emits no proof. --proof-unit proves only blob_driver and its callees;
it does not establish the complete harness. --full-proof requires full harness theorem,
typing, conditional verdict, exact used-premise audit and execution. A timeout fails.
No model dependency or full shared model proof is used in this standard-library-only
harness. Eight existing foreign contracts are used (open/close/prepare/bind/step/copy/
shape/finalize), plus ps_bind_blob and ps_copy_blob. The existing script and transaction
state contracts are not used by this harness and are not claimed as premises here.

C, SQLite, libc, backend and linkage remain trusted. Foreign copying contracts establish
length/type validity under that trust, not SQL semantics or C verification. Real-engine
assertions cover arbitrary bytes, empty versus NULL, prefix-like text, actual storage
class/hex/length, explicit rollback, reopen, wrong storage rejection, 4095-byte limits,
and aggregate raw-row byte caps. Returns are raw owned bytes (not PostgreSQL hex).
This is a private Connection API; it supplies no shared transaction poisoning contract.
