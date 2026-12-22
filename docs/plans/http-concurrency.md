# Bounded owned HTTP workers

Local slice stacked on the input checkpoint. Preserve the sequential API unchanged.
`LoopbackServer::serve_concurrent` consumes 1..32 owned (handler, context) pairs.
Each worker owns one mutable context and serves one connection at a time. Shared
application state must be supplied explicitly by the caller. No worker is detached;
all worker contexts are dropped before return. This runtime/compiler evidence is
not a new concurrency or socket theorem.

## Admission, drain and failure semantics

A short mutex critical section serializes nonblocking accept and the global accepted
connection count. No handlers, socket reads/writes or sleeps hold that lock. There
is no application queue and no thread per accepted request. Busy workers leave
clients in the OS backlog; clients may wait or be refused. Kernel backlog sizing
is outside this API. Every accepted connection, including failed/empty ones, consumes
the global cap. Request and body/head/response caps remain per connection. A checked
product of accepted connections and requests per connection bounds dispatch counters.
The elapsed request timeout is required and positive, as are existing I/O/poll limits.

The calling thread polls completion and closes the owned listener when shutdown or
the connection budget is observed. It then joins all workers. Workers check the same
shutdown flag before dispatch, finish an active response, and decline later buffered
requests. Blocking reads notice stop on timeout. Synchronous handlers and application
Drop implementations must finish cooperatively; there is no hard drain deadline or
preemption. A handler can commit a side effect before its request deadline expires.

Client transport/deadline failures are counted and isolated; their transport is
closed and no handler is retried. `requests` counts outer dispatches, including a
handler whose response encounters I/O failure. Parser rejections retain their mapped
response/close behavior. Handler errors, oversize responses, invalid response fields,
listener failures and startup failures request global stop and join started workers
before returning an error. Recover can supply application policies as before.
Errors return no partial aggregate report. Among multiple terminal errors, startup
failure wins; otherwise the first joined worker error in supplied worker order wins.

Thread startup is not atomic: an earlier worker may run before a later spawn fails.
Its effects cannot be rolled back. Spawn failure drops unstarted/failed contexts and
drains started workers. A pre-cancelled server starts no workers. Invalid limits drop
the consumed listener and contexts before starting any worker. Bind indicates a bound
listener, not proof that every worker has started. Panics are outside typed error
recovery: Rust unwinding requests stop via a guard and join reports WorkerPanic;
a native panic may terminate the process. No native panic-catching guarantee is made.

## Acceptance

The DB-free `server_concurrent` executable and `test-http-concurrent.py` exercise two
independent clients: one handler stays active, another responds without waiting for
it, and stop arrives while it is in flight. A delayed active response lets the harness
observe the listener closing during drain. The response completes, a buffered request
never runs, both owned contexts are dropped, and the listener is released. Separate
flows check the exact global connection budget and recovery from one transport timeout.
Cargo unit checks reject zero/33 workers before starting threads. Existing sequential
and parser tests stay in their original gates. The new native target/harness is added
to the package gate without removing any existing checks.

Production TLS, arbitrary streaming, HTTP/2, shared-state policy, a public internet
listener and full Express compatibility remain outside this slice.

Local evidence: final `scripts/check` passed (538 tests including doctests and all
existing gates plus the concurrent executable harness). The final proof-enabled
native executable passed the independent-client, stop/drain, listener closure while
active, connection cap, context drop and isolated transport-error flows. A separate
native consumer built through the public HTTP/server targets with the normal pinned
Bazel rules (`checked=take`) and passed the same real-socket acceptance. No compiler
thread override was used for this concurrency check. No new functional concurrency
postconditions are claimed. Hosted candidate CI remains pending publication.

Input's unchanged model test theorem is a separate memory constraint in this cloud
workspace; native concurrency depends only on HTTP and the standard library. An
initial shared Cargo target directory caused cross-worktree artifact collisions;
worktree target directories were separated before the final successful gate.
