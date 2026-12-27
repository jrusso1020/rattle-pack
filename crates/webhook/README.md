# pack_webhook

Opt-in receiver for a bounded subset of [Standard Webhooks v1](https://github.com/standard-webhooks/standard-webhooks/blob/main/spec/standard-webhooks.md).
Run the [loopback example](examples/receive.rs) with synthetic inputs on Linux
with stable Rust, a C compiler, ar and OpenSSL 3 development libraries.

```sh
cargo run --locked --offline --manifest-path crates/webhook/Cargo.toml --example receive
cargo test --locked --offline --manifest-path crates/webhook/Cargo.toml
```

The example connects only to its own ephemeral loopback socket. Its clock,
keys and signatures are public fixtures. Never deploy them. The crate has
its own Cargo workspace so other packages need no additional dependencies.

## Receive one delivery

Add `pack_webhook = { path = "../rattle-pack/crates/webhook" }` to the
dependencies of a project beside this checkout. The crate re-exports
`pack_http`'s RequestParser and Request. Configure parser limits (for example,
4096 header bytes and 16384 body bytes). Preserve duplicate fields and pass
the original body before any parsing, decompression or normalization.

```rust
use pack_webhook::{Claims, Delivery, Error, Request, Verifier};

fn events<'a>(
    request: &'a Request,
    verifier: &Verifier,
    now: u64,
    claims: &mut impl Claims,
) -> Result<Delivery<'a>, Error> {
    if request.target != b"/events" {
        return Err(Error::Malformed);
    }
    verifier.receive(request, now, 60, claims)
}
```

- Authenticate transport separately. Pin the route and host before selecting
  the verifier. Neither is signed. Isolate secrets and claim stores per
  endpoint. Keep keys, signatures and payloads out of logs and error responses.
- Configure `Verifier { current, previous: None }` with exactly 32 **decoded**
  random key bytes. Decode the Base64 after `whsec_` outside this library.
  During rotation set `previous: Some(old_key)` only for the overlap window.
  All configured keys are checked against every well-formed signature.
- Pass trusted, synchronized Unix seconds for each call. Keep one skew policy
  per endpoint, 0–300 seconds inclusive. Zero demands an exact match. Reject
  requests when the clock is unavailable. Clock rollback or later widening
  the window can allow replays after entries have expired.
- Handle business data only after success. The returned body borrows the
  exact signed bytes. Validate its schema separately.

## Accepted envelope

POST with one each of `webhook-id`, `webhook-timestamp` and `webhook-signature`.
Names are case-insensitive. The HTTP parser trims outer whitespace. IDs use
1–128 ASCII letters, digits, underscores or hyphens. Time is canonical unsigned
decimal seconds. The signature field contains one or two `v1,` entries
separated by one ASCII space, each with a canonical padded Base64 SHA-256
tag. Bodies may contain any bytes up to 16 KiB. HMAC-SHA256 covers
`id.timestamp.` followed immediately by those bytes.

[The Svix guide](https://docs.svix.com/receiving/verifying-payloads/how-manual)
illustrates the same raw-byte and rotation requirements. This receiver uses
only the standard header names. It does not accept Svix aliases, asymmetric
v2a signatures or [Stripe's distinct envelope](https://docs.stripe.com/webhooks/signature).

## Replay and application effects

Reuse one `LocalClaims::new(limit)` across requests. It scans at most
`limit` IDs and fails closed when full. A valid retry with the same ID
extends retention to the later signed deadline. Invalid deliveries cannot
reserve IDs. Retention ends after the inclusive deadline. A later re-signed
retry, another process or a restart can deliver that ID again.

A successful receive reserves the ID **before** business processing. A crash
or handler failure can suppress retries until expiry. For durable processing,
implement `Claims` with an atomic unique insert scoped by endpoint and ID.
Keep the record for the full retry horizon. Use the same open transaction
for the claim and application write or outbox enqueue. Roll back on failure
and acknowledge only after commit. Return a storage error on uncertainty.
The example provides neither persistence nor exactly-once effects.

## Native check

With the [pinned Bazel and Rattle toolchain](../../docs/verification.md#separate-crates)
and recorded library evidence, run from the repository root.

```sh
bazel build --override_module=rattle="$RATTLE" --define checked=take --jobs=2 \
  --sandbox_default_allow_network=false //crates/webhook:receive
scripts/test-webhook
```

The script checks the sole named foreign assumption, runs the example and
repeats with the OpenSSL null provider to verify denial on provider failure.
The [C bridge](webhook.c) borrows fixed buffers for one call. It checks the
input bound, invokes OpenSSL EVP_Q_mac and EVP_EncodeBlock, then compares
44 bytes with CRYPTO_memcmp. Only the comparison has a constant-time
guarantee. The linked verdict is conditional on
`pack_webhook::pack_webhook_v1`. It checks existing contracts and supplies
no functional proof of authentication, replay, timing or the executable.
Trust the ABI, C bridge, OpenSSL provider, backend, linker and libc.
