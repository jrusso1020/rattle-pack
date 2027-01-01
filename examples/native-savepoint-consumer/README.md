# Independent savepoint acceptance

This consumer imports only shared `savepoint_recovery.rs`. The original nested
consumer and every original assertion remain separate; its source was verified
equal modulo whitespace to post-P22 commit `6fb5e585`. MySQL uses opt-in ten
premises here and default nine for the old nested root; SQLite retains ten each.

Create and separate-process verify require exactly seed1 and durable3; temporary
duplicate and nested outer/inner work must be absent. The MySQL loss/auto-end/
no-reconnect C probe remains mandatory. Each root has its own strict graph, source,
authenticated-cache, conditional-build and runtime receipt. There is no combined
program theorem claim. Aggregate resource limits are unchanged. Normal hosted
proof/verdict/runtime and proof-budget fit remain pending.
