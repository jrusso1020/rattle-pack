//! Prepared statements belong to exactly one PostgreSQL connection.
use super::{message, verified, Error, Phase};

pub(super) const MAX_CAPACITY: usize = 64;

struct Entry {
    slot: usize,
    sql: String,
}

/// Least recently used first. No bound values or rows are retained.
pub(super) struct Cache {
    capacity: usize,
    entries: Vec<Entry>,
}

pub(super) struct Request {
    pub bytes: Vec<u8>,
    pub phase: Phase,
}

impl Cache {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            entries: Vec::new(),
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn reusable(&self) -> bool {
        !self.entries.is_empty() && self.entries.iter().all(|e| !e.sql.is_empty())
    }

    // The server can return entries in any order. Require a one-to-one match
    // even if the application used SQL functions that manage statements.
    pub fn matches_inventory(&self, rows: &[super::Row]) -> bool {
        if rows.len() != self.entries.len() {
            return false;
        }
        self.entries.iter().all(|entry| {
            let name = format!("pack_{}", entry.slot);
            rows.iter().any(|row| {
                matches!(row.as_slice(),
                    [Some(key), Some(sql)] if key == name.as_bytes() && sql == entry.sql.as_bytes()
                )
            })
        })
    }

    pub fn request(&mut self, sql: &str, params: &[Option<&[u8]>]) -> Result<Request, Error> {
        if self.capacity == 0 {
            return Ok(Request {
                bytes: unnamed(sql, params)?,
                phase: Phase::Parse,
            });
        }
        let hit = self.entries.iter().position(|entry| entry.sql == sql);
        let reuse = hit
            .or_else(|| self.entries.iter().position(|entry| entry.sql.is_empty()))
            .or_else(|| (self.entries.len() == self.capacity).then_some(0));
        let slot = reuse.map_or(self.entries.len(), |i| self.entries[i].slot);
        let phase = match (hit, reuse) {
            (Some(_), _) => Phase::Bind,
            (None, Some(_)) => Phase::Close,
            (None, None) => Phase::Parse,
        };
        // Validate all input before touching the LRU, even on a hit.
        let bytes = encode(sql, params, &format!("pack_{slot}"), &phase)?;
        let entry = match reuse {
            Some(i) if hit.is_some() => self.entries.remove(i),
            previous => {
                if let Some(i) = previous {
                    self.entries.remove(i);
                }
                Entry {
                    slot,
                    sql: sql.to_owned(),
                }
            }
        };
        self.entries.push(entry);
        Ok(Request { bytes, phase })
    }

    /// A rejection may occur before or after ParseComplete. After savepoint
    /// recovery, Close is valid whether or not the name exists on the server.
    pub fn invalidate_last(&mut self) {
        if let Some(entry) = self.entries.last_mut() {
            entry.sql.clear();
        }
    }
}

pub(super) fn unnamed(sql: &str, params: &[Option<&[u8]>]) -> Result<Vec<u8>, Error> {
    encode(sql, params, "", &Phase::Parse)
}

fn encode(
    sql: &str,
    params: &[Option<&[u8]>],
    name: &str,
    phase: &Phase,
) -> Result<Vec<u8>, Error> {
    if sql.is_empty() || sql.len() > 8192 || sql.as_bytes().contains(&0) || params.len() > 16 {
        return Err(Error::InvalidInput);
    }
    let mut packet = Vec::new();
    if matches!(phase, Phase::Close) {
        let mut close = vec![b'S'];
        close.extend_from_slice(name.as_bytes());
        close.push(0);
        packet.push(b'C');
        message(&mut packet, &close);
    }
    if !matches!(phase, Phase::Bind) {
        let mut parse = name.as_bytes().to_vec();
        parse.push(0);
        parse.extend_from_slice(sql.as_bytes());
        parse.extend_from_slice(&[0, 0, 0]);
        packet.push(b'P');
        message(&mut packet, &parse);
    }
    let mut bind = vec![0];
    bind.extend_from_slice(name.as_bytes());
    bind.extend_from_slice(&[0, 0, 0]);
    bind.extend_from_slice(&(params.len() as u16).to_be_bytes());
    for &value in params {
        let Some(value) = value else {
            verified::bind_null(&mut bind);
            continue;
        };
        if value.len() > 8192 || value.contains(&0) || !verified::bind_text(&mut bind, value) {
            return Err(Error::InvalidInput);
        }
    }
    bind.extend_from_slice(&[0, 0]);
    packet.push(b'B');
    message(&mut packet, &bind);
    // Always use an unnamed portal. Sync terminates this one execution.
    packet.extend_from_slice(b"E\0\0\0\x09\0\0\0\0\0S\0\0\0\x04");
    Ok(packet)
}

#[cfg(test)]
mod tests {
    use super::super::{receive_from, AUTOCOMMIT};
    use super::*;

    #[test]
    fn retention_requires_the_exact_protocol_statement_inventory() {
        let mut cache = Cache::new(2);
        assert!(!cache.reusable());
        cache.request("SELECT 1", &[]).unwrap();
        cache.request("SELECT 2", &[]).unwrap();
        let row = |name: &str, sql: &str| {
            vec![
                Some(name.as_bytes().to_vec()),
                Some(sql.as_bytes().to_vec()),
            ]
        };
        let a = row("pack_0", "SELECT 1");
        let b = row("pack_1", "SELECT 2");
        assert!(cache.matches_inventory(&[b.clone(), a.clone()]));
        assert!(!cache.matches_inventory(std::slice::from_ref(&a)));
        assert!(!cache.matches_inventory(&[a.clone(), a.clone()]));
        assert!(!cache.matches_inventory(&[a.clone(), row("pack_1", "SELECT 3")]));
        assert!(!cache.matches_inventory(&[a.clone(), b, row("other", "SELECT 3")]));
        cache.invalidate_last();
        assert!(!cache.reusable());
    }

    #[test]
    fn cache_rebinds_values_and_evicts_only_after_local_validation() {
        let mut cache = Cache::new(2);
        let sql = "SELECT $1::text";
        let first = cache.request(sql, &[Some(b"first")]).unwrap();
        assert_eq!(first.bytes[0], b'P');
        assert!(first.bytes[5..].starts_with(b"pack_0\0SELECT $1::text\0"));
        cache.request("SELECT 2", &[]).unwrap();
        let hit = cache.request(sql, &[None]).unwrap();
        assert_eq!(
            hit.bytes.as_slice(),
            b"B\0\0\0\x16\0pack_0\0\0\0\0\x01\xff\xff\xff\xff\0\0E\0\0\0\x09\0\0\0\0\0S\0\0\0\x04"
        );
        assert!(cache.request("SELECT 3", &[Some(b"bad\0")]).is_err());
        assert!(cache.request(sql, &[Some(b"bad\0")]).is_err());
        let replace = cache.request("SELECT 3", &[]).unwrap();
        assert!(replace.bytes.starts_with(b"C\0\0\0\x0cSpack_1\0P"));
        assert_eq!(cache.request(sql, &[Some(b"")]).unwrap().bytes[0], b'B');
        cache.invalidate_last();
        assert_eq!(cache.request(sql, &[Some(b"new")]).unwrap().bytes[0], b'C');
    }

    #[test]
    fn each_request_requires_its_own_acknowledgements() {
        let mut cache = Cache::new(1);
        let mut negative = Cache::new(1);
        let done = b"2\0\0\0\x04C\0\0\0\x0dSELECT 0\0Z\0\0\0\x05I";
        let parsed = [b"1\0\0\0\x04".as_slice(), done].concat();
        let closed = [b"3\0\0\0\x04".as_slice(), &parsed].concat();
        for (sql, correct, wrong) in [
            ("SELECT 1", &parsed[..], &done[..]),
            ("SELECT 1", &done[..], &parsed[..]),
            ("SELECT 2", &closed[..], &parsed[..]),
        ] {
            let request = cache.request(sql, &[]).unwrap();
            let mut input = correct;
            assert!(receive_from(&mut input, AUTOCOMMIT, 1, request.phase).is_ok());
            assert!(input.is_empty());
            let mut input = wrong;
            let phase = negative.request(sql, &[]).unwrap().phase;
            assert!(matches!(
                receive_from(&mut input, AUTOCOMMIT, 1, phase),
                Err(Error::Protocol)
            ));
        }
    }
}
