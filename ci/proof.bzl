"""Expose a single existing proof output for cold-build experiments."""

load("@rattle//bazel:proofs.bzl", "ProofInfo")

def _proof_output_impl(ctx):
    crate = ctx.attr.crate
    proof = crate[ProofInfo]
    if ctx.attr.linked:
        # Verdict inputs also include dependencies. Select only this crate.
        outputs = [f for f in proof.theorems.to_list() if f.owner == crate.label and f.basename == crate.label.name + ".linked-theorem"]
        if len(outputs) != 1:
            fail("expected one linked test theorem for %s" % crate.label)
    else:
        # For a regular shared library this also runs its typing action.
        outputs = [proof.theorem]
    return [DefaultInfo(files = depset(outputs))]

proof_output = rule(
    implementation = _proof_output_impl,
    attrs = {
        "crate": attr.label(mandatory = True, providers = [ProofInfo]),
        "linked": attr.bool(),
    },
)
