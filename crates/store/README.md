# pack_store

Small binary objects in one private directory. Linux x86-64 research preview.
The library uses only std. The isolated Cargo workspace keeps platform-specific
file flags out of portable builds. Only the upload example needs the local HTTP
and HTTP server crates.

## Store a file

Create a private directory owned by the application, for example with
`mktemp -d`. Use an absolute path with no trailing slash or symlink components.
Pass that path as the first argument to this consumer.

```toml
[dependencies]
pack_store = { path = "../rattle-pack/crates/store" }
```

```rust
use pack_store::{Local, Key, Error};
fn main() {
    let root = std::env::args().nth(1).unwrap();
    let store = Local::open(&root, 3).unwrap();
    let key = Key::new("order_1").unwrap();
    assert!(Key::new("../escape").is_err());
    assert!(!store.exists(&key).unwrap());
    store.put(&key, b"abc").unwrap();
    assert_eq!(store.put(&key, b"toolong"),Err(Error::TooLarge));
    assert_eq!(store.get(&key).unwrap(),b"abc");
    store.put(&key, b"").unwrap();
    assert!(store.get(&key).unwrap().is_empty());
    assert!(store.delete(&key).unwrap());
    assert_eq!(store.get(&key), Err(Error::NotFound));
    assert!(!store.delete(&key).unwrap());
}
```

For a separate native module depend on `@rattle_pack//crates/store:pack_store`
and `@rattle//library/std`. No provider credentials or background service are needed.

## Exercise a real upload

From the repository root with stable Rust and Python 3 on Linux x86-64:

```sh
cargo test --offline --locked --manifest-path crates/store/Cargo.toml
scripts/store-upload
```

The [loopback application](examples/upload.rs) accepts one connection per
process. POST /sample takes one multipart file named file. The server chooses
the key sample and ignores the client filename. GET /sample returns the bytes.
The HTTP body is limited to 1024 bytes, the part data to 512 and the stored
value to 256. The script starts new processes against one temporary directory,
checks binary round-trip after restart, rejects an oversized replacement and
tests a linked entry and a root swapped after startup. The fixed slot is shared
by every caller. This demonstration has no authentication or access policy.

For the [pinned Rattle distribution](../../docs/verification.md), run the same
loopback checks on a proof-enabled executable:

```sh
work=$(mktemp -d)
scripts/stage "$work/store_app" crates/store/examples/upload.rs http http_server store
rattle-run --proved --threads 2 --build-only -o "$work/upload" "$work/store_app"
scripts/store-upload "$work/upload"
```

The equivalent in-repository Bazel target is `//crates/store:store_upload`.
The application and storage semantics are tested at runtime. No new theorem
covers paths, filesystem contents, upload authorization, persistence or atomicity.

## Contract and limits

- Key accepts 1–64 ASCII letters, digits, underscores or hyphens. Identifiers are
  case sensitive. Choose unique IDs in application code. Keys confer no authority.
- Local::open accepts a per-object limit from zero through 16 MiB inclusive.
  put rejects larger inputs before touching disk. get checks the opened size and
  counts bytes during reading. Memory and disk use across calls, number of files
  and aggregate quotas are application policy.
- get returns NotFound for an absent key. exists and delete return false for
  absence. UnsafeEntry rejects links, multiply linked files and nonregular
  entries. Busy means the staging name exists. InvalidKey, InvalidLimit and
  InvalidRoot cover validation errors. OS failures retain only Io(ErrorKind).
  A concurrent removal can surface as an IO error after the initial check.
- put writes a mode-0600 file with exclusive creation, then renames it over the
  old value in the same directory. Readers see a complete old or new file on
  normal local filesystems with atomic rename. An interrupted writer can leave
  .pending-KEY behind. Stop writers and inspect and remove abandoned staging
  files offline before retrying. No fsync, delayed close-error reporting,
  power-loss durability, multi-key transaction or conditional update guarantee.
  Serialize conflicting changes if order matters.

## Filesystem boundary

Require a trusted application-owned local directory with no group or other
permission bits, trusted ancestors at setup, genuine Linux procfs mounted at
/proc and ordinary filesystem semantics. Each directory component opens with
O_DIRECTORY and O_NOFOLLOW relative to a held descriptor through /proc/self/fd.
The final descriptor stays open. The code checks the procfs reference against
the opened directory's device and inode. Blob paths have one generated
component. Reads reject nonregular entries before opening, use O_NOFOLLOW and
O_NONBLOCK, and recheck the opened file. Exclusive staging, rename and unlink
never write through a final symlink.

The application must control this directory and prevent other writers from
tampering with its contents. Permissions are checked, ownership is a deployment
precondition. This is not a sandbox for malicious same-user code, device nodes,
hostile mounts or an attacker able to replace staging files. Unsupported targets
fail compilation. Missing procfs or unsafe initialization fails closed.

## Scope

[Rails Active Storage](https://api.rubyonrails.org/classes/ActiveStorage/Service.html)
separates key-based object operations from attachment metadata and URLs.
[Go Cloud blob](https://pkg.go.dev/gocloud.dev/blob) offers whole-object
operations alongside streaming. This first slice prioritizes bounded local
bytes, explicit failure and a restartable upload example. The existing
pack_http_server multipart parser supplies borrowed bytes. Neither outbound
pack_http_client nor pack_https_client is needed. Streaming, remote providers,
checksums, signed URLs and automatic cleanup are deferred.
