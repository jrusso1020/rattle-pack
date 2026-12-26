//! Small process-local LRU cache. See the package README for cost and consistency limits.
#![forbid(unsafe_code)]

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// Both budgets and the time to live must be positive.
    InvalidLimits,
    /// This key and value alone exceed the payload budget.
    TooLarge,
    /// A panic interrupted an operation. Replace the cache.
    Poisoned,
}

struct Entry {
    key: Box<str>,
    value: Box<[u8]>,
    written: Instant,
}

impl Entry {
    fn bytes(&self) -> usize {
        self.key.len() + self.value.len()
    }
}

/// Share one instance across workers with an Arc. Each method takes one lock.
pub struct Cache {
    max_entries: usize,
    max_bytes: usize,
    ttl: Duration,
    clock: Box<dyn Fn() -> Instant + Send + Sync>,
    // Least recently used at the front.
    entries: Mutex<VecDeque<Entry>>,
}

impl Cache {
    /// Count UTF-8 key bytes and value bytes. Expiration runs from the last put.
    pub fn new(max_entries: usize, max_bytes: usize, ttl: Duration) -> Result<Self, Error> {
        Self::with_clock(max_entries, max_bytes, ttl, Instant::now)
    }

    /// Supply a monotonic clock. It runs under the lock and must never reenter this cache.
    pub fn with_clock(
        max_entries: usize,
        max_bytes: usize,
        ttl: Duration,
        clock: impl Fn() -> Instant + Send + Sync + 'static,
    ) -> Result<Self, Error> {
        if max_entries == 0 || max_bytes == 0 || ttl.is_zero() {
            return Err(Error::InvalidLimits);
        }
        Ok(Self {
            max_entries,
            max_bytes,
            ttl,
            clock: Box::new(clock),
            entries: Mutex::default(),
        })
    }

    fn lock(&self) -> Result<MutexGuard<'_, VecDeque<Entry>>, Error> {
        self.entries.lock().map_err(|_| Error::Poisoned)
    }

    /// Return a copy on a hit. Missing and expired keys both yield Ok(None).
    /// A hit refreshes recency without extending the TTL.
    pub fn get(&self, key: &str) -> Result<Option<Vec<u8>>, Error> {
        let mut entries = self.lock()?;
        let Some(index) = entries.iter().position(|e| &*e.key == key) else {
            return Ok(None);
        };
        let entry = entries.remove(index).unwrap();
        if (self.clock)().duration_since(entry.written) >= self.ttl {
            return Ok(None);
        }
        let value = entry.value.to_vec();
        entries.push_back(entry);
        Ok(Some(value))
    }

    /// Reject oversized writes before changing anything, including an existing value.
    /// Reclaim expired entries first, then evict until both limits hold.
    pub fn put(&self, key: &str, value: &[u8]) -> Result<(), Error> {
        let remaining = self
            .max_bytes
            .checked_sub(key.len())
            .and_then(|n| n.checked_sub(value.len()))
            .ok_or(Error::TooLarge)?;
        let mut entries = self.lock()?;
        let now = (self.clock)();
        entries.retain(|e| &*e.key != key && now.duration_since(e.written) < self.ttl);
        let mut used = entries.iter().map(Entry::bytes).sum::<usize>();
        while entries.len() >= self.max_entries || used > remaining {
            used -= entries.pop_front().unwrap().bytes();
        }
        entries.push_back(Entry {
            key: key.into(),
            value: value.into(),
            written: now,
        });
        Ok(())
    }

    /// Invalidate a key. Deleting a missing key succeeds.
    pub fn delete(&self, key: &str) -> Result<(), Error> {
        self.lock()?.retain(|e| &*e.key != key);
        Ok(())
    }

    /// Invalidate every key in this instance.
    pub fn clear(&self) -> Result<(), Error> {
        self.lock()?.clear();
        Ok(())
    }
}
