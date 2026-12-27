# Matching successful-main consumer seed (bounded option)

This patch uses unchanged scripts/ci-seed receipt authentication: successful main
push only, exact input/host-image key, authenticated artifact digest, then exact
Actions cache payload digest verification before import. No branch cache, prefix
restore key, forged runner identity or broader write token is allowed. Workflow
permissions add actions:read for successful-main metadata; no cache upload occurs.
Missing receipt or payload hard-stops before the guarded package proof. The native
package workflow requires the authenticated seed. This guarded acceptance script
now requires a disk hit for the ordinary model test theorem; an
uncached full proof is a separate experiment, not part of this gate.

BAZEL_DISK_CACHE is passed to the fixed guarded package command. The exact existing
bazel-check modify_execution_info flag permits only RattleTheorem/Contracts reuse;
analysis, typing, linking, verdicts, new consumer obligations and runtime acceptance
must still run normally. Bazel revalidates action inputs. A receipt/cache payload
hit is not proof that a particular action will hit: module identity/exec paths,
arguments and inputs can still differ. This patch does NOT guarantee a cached-only
Bazel build; individual action cache misses remain possible under the same hard
12GiB/16GiB/65-minute resource guard. No supported per-action disk-cache-only switch
has been established, so do not claim absence of cold action work after receipt hit.

The main key includes check.yml, ci-seed/fetch-rattle, normalized bazel-check,
MODULE, ci/BUILD and proof.bzl, external HTTP consumer configs, Bazel configs,
model source/proof tree and host image/version/architecture. Therefore PR72's older
base cannot consume a seed produced for main's newer CI73 definition by pretending
they match. Integrate actual current main (ba0cf73 at review), then require a
successful matching-main consumers seed before retry. No CI files were copied here.
Root/external action graph differences make the consumers seed appropriate, not
root packages seed; actual external-module action hits remain unmeasured.

Local tests prove absent/invalid seed directory stops before any Bazel call, check
receipt-before-proof ordering and exact fresh-action flags; existing guard tests
and actionlint pass. No hosted run, proof, cache authentication request or cache
restore was executed locally. If strict no-cold-action execution is required even
after authenticated payload import, this patch is insufficient: review a supported
Bazel cache-only mode or exact action-cache availability probe first. Do not retry
an unchanged failing theorem merely because a valid seed archive exists.

## Reviewed disk-hit preflight and bounded cold-action watcher

Before compiling, the package entry point queries the configured default and
`_validation` files of `//:consumer` and `@rattle_pack//ci:model-tests`. It walks
the producers and inputs in each `aquery` graph from those files. Bazel also
registers sibling actions that the requested outputs do not consume. The ordinary
`pack_model.tests.theorem` must be a consumer validation and the sole prime
output. Its action key, inputs, command, execution settings and outputs must
agree. If either closure requires test contracts or the linked test theorem,
stop and review a separate external producer. Check still proves the linked
test harness in the root module.

The prime uses the consumer's external workspace, output base, authenticated
cache and flags. Within 180 seconds it must produce exactly one matching
ordinary theorem SpawnExec record with `cacheHit=true`, runner `disk cache hit`
and successful status and exit code. Missing, malformed, duplicate, remote or
mismatched evidence fails closed. The final consumer build still requests all
validations. Bazel may omit persistent action-cache hits from its execution log
after the preflight.

An independent 20 ms poller scans ONLY its dedicated unified service cgroup and
subgroups while both preflight and final build run. Actual execution of a
pack_model --tests theorem with the protected output suffix causes CACHE_MISS and
service failure; systemd's unchanged control-group stop kills remaining work.
Permission/visibility failures also stop. Other library typing, linking and new
consumer proofs remain enabled. The hard OOM/deadline guard is unchanged.
Polling has a race: a compiler can start and consume CPU before the next scan,
and a short-lived action can evade observation. This is minimal-cost detection,
NOT a kernel guarantee of zero cold proof execution. Preflight successful disk-hit
evidence is mandatory even if polling observes no process. No unsupported remote
cache-only flag is used.

Official schema: https://raw.githubusercontent.com/bazelbuild/bazel/9.3.1/src/main/protobuf/spawn.proto
