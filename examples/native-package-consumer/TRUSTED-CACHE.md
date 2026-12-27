# Matching successful-main consumer seed (bounded option)

This patch uses unchanged scripts/ci-seed receipt authentication: successful main
push only, exact input/host-image key, authenticated artifact digest, then exact
Actions cache payload digest verification before import. No branch cache, prefix
restore key, forged runner identity or broader write token is allowed. Workflow
permissions add actions:read for successful-main metadata; no cache upload occurs.
Missing receipt or payload hard-stops before the guarded package proof. The native
package workflow enables this option; local callers can omit it for an explicitly
cold build, which this checkpoint does not authorize or execute.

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
