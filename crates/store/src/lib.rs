//! Small opaque-key blobs in a private local directory on Linux x86-64.
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
compile_error!("pack_store requires Linux x86-64 and trusted procfs");

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

const DIRECTORY: i32 = 0x10000;
const NOFOLLOW: i32 = 0x20000;
const NONBLOCK: i32 = 0x800;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    InvalidKey,
    InvalidRoot,
    InvalidLimit,
    UnsafeEntry,
    TooLarge,
    NotFound,
    Busy,
    Io(io::ErrorKind),
}

fn io_error(e: io::Error) -> Error {
    Error::Io(e.kind())
}

/// An application identifier, never a client filename or a path.
#[derive(Clone, PartialEq, Eq)]
pub struct Key(String);
impl Key {
    pub fn new(value: &str) -> Result<Self, Error> {
        if value.is_empty()
            || value.len() > 64
            || !value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(Error::InvalidKey);
        }
        Ok(Self(value.to_string()))
    }
}

/// A descriptor pins the root even if its original pathname is replaced.
pub struct Local {
    dir: File,
    max: usize,
}

fn directory(path: &str) -> Result<File, Error> {
    OpenOptions::new()
        .read(true)
        .custom_flags(DIRECTORY | NOFOLLOW)
        .open(path)
        .map_err(io_error)
}

fn child(dir: &File, name: &str) -> String {
    format!("/proc/self/fd/{}/{}", dir.as_raw_fd(), name)
}

fn regular(metadata: &fs::Metadata) -> Result<(), Error> {
    if metadata.is_file() && metadata.nlink() == 1 {
        Ok(())
    } else {
        Err(Error::UnsafeEntry)
    }
}

impl Local {
    /// Existing absolute, owner-private directory. No symlinks in its path.
    pub fn open(root: &str, max_bytes: usize) -> Result<Self, Error> {
        if max_bytes > 16 * 1024 * 1024 {
            return Err(Error::InvalidLimit);
        }
        if !root.starts_with('/') || root.len() > 4095 || root.as_bytes().contains(&0) {
            return Err(Error::InvalidRoot);
        }
        let mut dir = directory("/")?;
        for part in root[1..].split('/') {
            if part.is_empty() || part == "." || part == ".." {
                return Err(Error::InvalidRoot);
            }
            dir = directory(&child(&dir, part))?;
        }
        let meta = dir.metadata().map_err(io_error)?;
        let pinned = fs::metadata(child(&dir, ".").as_str()).map_err(io_error)?;
        if meta.mode() & 0o077 != 0 || pinned.dev() != meta.dev() || pinned.ino() != meta.ino() {
            return Err(Error::InvalidRoot);
        }
        Ok(Self {
            dir,
            max: max_bytes,
        })
    }

    fn path(&self, key: &Key) -> String {
        child(&self.dir, &format!("blob-{}", key.0))
    }

    pub fn exists(&self, key: &Key) -> Result<bool, Error> {
        match fs::symlink_metadata(self.path(key).as_str()) {
            Ok(metadata) => {
                regular(&metadata)?;
                Ok(true)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(io_error(e)),
        }
    }

    /// Publish only after writing the complete payload. Leftover staging
    /// files block writes to that key until an offline operator removes them.
    pub fn put(&self, key: &Key, bytes: &[u8]) -> Result<(), Error> {
        if bytes.len() > self.max {
            return Err(Error::TooLarge);
        }
        self.exists(key)?;
        let stage = child(&self.dir, &format!(".pending-{}", key.0));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(NOFOLLOW)
            .open(stage.as_str())
            .map_err(|e| {
                if e.kind() == io::ErrorKind::AlreadyExists {
                    Error::Busy
                } else {
                    io_error(e)
                }
            })?;
        let write = file.write_all(bytes).map_err(io_error);
        drop(file);
        let result = write
            .and_then(|_| fs::rename(stage.as_str(), self.path(key).as_str()).map_err(io_error));
        if result.is_err() {
            let _ = fs::remove_file(stage.as_str());
        }
        result
    }

    pub fn get(&self, key: &Key) -> Result<Vec<u8>, Error> {
        if !self.exists(key)? {
            return Err(Error::NotFound);
        }
        let mut file = OpenOptions::new()
            .read(true)
            .custom_flags(NOFOLLOW | NONBLOCK)
            .open(self.path(key).as_str())
            .map_err(io_error)?;
        let metadata = file.metadata().map_err(io_error)?;
        regular(&metadata)?;
        if metadata.len() > self.max as u64 {
            return Err(Error::TooLarge);
        }
        let mut result = Vec::new();
        let mut buffer = [0u8; 4096];
        loop {
            let n = file.read(&mut buffer).map_err(io_error)?;
            if n == 0 {
                return Ok(result);
            }
            if n > self.max - result.len() {
                return Err(Error::TooLarge);
            }
            result.extend_from_slice(&buffer[..n]);
        }
    }

    /// Returns false for an absent key.
    pub fn delete(&self, key: &Key) -> Result<bool, Error> {
        if !self.exists(key)? {
            return Ok(false);
        }
        fs::remove_file(self.path(key).as_str()).map_err(io_error)?;
        Ok(true)
    }
}
