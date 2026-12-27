use pack_store::{Error, Key, Local};
use std::fs::{self, DirBuilder};
use std::os::unix::fs::{symlink, DirBuilderExt};
use std::path::PathBuf;

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("store-{}-{name}", std::process::id()));
        DirBuilder::new().mode(0o700).create(&dir).unwrap();
        Self(dir)
    }
    fn open(&self, limit: usize) -> Local {
        Local::open(self.0.to_str().unwrap(), limit).unwrap()
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn identifiers_are_not_paths() {
    for invalid in [
        "",
        ".",
        "..",
        "/tmp",
        "a/b",
        "a\\b",
        "a%2fb",
        "x\0y",
        "ℤ",
        &"a".repeat(65),
    ] {
        assert!(matches!(Key::new(invalid), Err(Error::InvalidKey)));
    }
    assert!(Key::new(&"a".repeat(64)).is_ok());
    assert!(matches!(
        Local::open("/tmp", 16 * 1024 * 1024 + 1),
        Err(Error::InvalidLimit)
    ));
}

#[test]
fn replacing_an_ancestor_cannot_redirect_a_live_store() {
    let tmp = Scratch::new("pin");
    let parent = tmp.0.join("parent");
    let saved = tmp.0.join("saved");
    let outside = tmp.0.join("outside");
    for dir in [&parent, &outside] {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir.join("blobs"))
            .unwrap();
    }
    let path = parent.join("blobs");
    let store = Local::open(path.to_str().unwrap(), 8).unwrap();
    let key = Key::new("x").unwrap();
    fs::rename(&parent, &saved).unwrap();
    symlink(&outside, &parent).unwrap();
    assert!(Local::open(path.to_str().unwrap(), 8).is_err());
    assert!(Local::open(parent.to_str().unwrap(), 8).is_err());
    fs::write(outside.join("blobs/blob-x"), b"sentinel").unwrap();
    store.put(&key, b"inside").unwrap();
    assert_eq!(fs::read(saved.join("blobs/blob-x")).unwrap(), b"inside");
    assert_eq!(store.get(&key).unwrap(), b"inside");
    assert!(store.delete(&key).unwrap());
    assert_eq!(fs::read(outside.join("blobs/blob-x")).unwrap(), b"sentinel");
}

#[test]
fn stale_stage_and_linked_files_are_never_used() {
    let tmp = Scratch::new("stage");
    let store = tmp.open(4);
    let key = Key::new("id").unwrap();
    store.put(&key, b"old").unwrap();
    let stage = tmp.0.join(".pending-id");
    fs::write(&stage, b"incomplete").unwrap();
    assert_eq!(tmp.open(4).put(&key, b"new"), Err(Error::Busy));
    assert_eq!(store.get(&key).unwrap(), b"old");
    fs::remove_file(&stage).unwrap();
    let other = tmp.0.join("other");
    fs::write(&other, b"safe").unwrap();
    symlink(&other, &stage).unwrap();
    assert_eq!(store.put(&key, b"new"), Err(Error::Busy));
    assert_eq!(fs::read(&other).unwrap(), b"safe");
    fs::hard_link(tmp.0.join("blob-id"), tmp.0.join("alias")).unwrap();
    assert_eq!(store.get(&key), Err(Error::UnsafeEntry));
    assert_eq!(store.delete(&key), Err(Error::UnsafeEntry));
}

#[test]
fn read_budget_is_independent_of_writer_and_delete_is_idempotent() {
    let tmp = Scratch::new("limits");
    let key = Key::new("A_0-1").unwrap();
    let store = tmp.open(4097);
    let smaller = tmp.open(4096);
    store.put(&key, &[13; 4097]).unwrap();
    assert_eq!(smaller.get(&key), Err(Error::TooLarge));
    assert_eq!(store.get(&key).unwrap(), vec![13; 4097]);
    store.put(&key, b"").unwrap();
    assert!(tmp.open(0).get(&key).unwrap().is_empty());
    assert!(store.delete(&key).unwrap());
    assert!(!store.delete(&key).unwrap());
    assert!(!store.exists(&key).unwrap());
    assert_eq!(store.get(&key), Err(Error::NotFound));
}
