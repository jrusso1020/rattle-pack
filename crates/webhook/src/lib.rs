//! Bounded Standard Webhooks v1 receiver. Route to the correct endpoint first.
pub use pack_http::{Request, RequestParser};

unsafe extern "C" {
    safe fn pack_webhook_v1(
        key: &[u8; 32],
        data: &[u8; 16534],
        len: usize,
        signature: &[u8; 44],
    ) -> i32;
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Malformed,
    OutsideWindow,
    InvalidSignature,
    Crypto,
    Replay,
    Unavailable,
}

/// Atomically reserve an authenticated ID in one endpoint's namespace.
/// Return false for a duplicate and Err on storage failure. Keep reservations
/// through the inclusive deadline and preferably the entire retry horizon.
pub trait Claims {
    fn claim(&mut self, id: &[u8], now: u64, through: u64) -> Result<bool, Error>;
}

/// Single-process replay window. Full stores reject new IDs without eviction.
pub struct LocalClaims {
    limit: usize,
    entries: Vec<(Vec<u8>, u64)>,
}

impl LocalClaims {
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            entries: Vec::new(),
        }
    }
}

impl Claims for LocalClaims {
    fn claim(&mut self, id: &[u8], now: u64, through: u64) -> Result<bool, Error> {
        self.entries.retain(|(_, end)| *end >= now);
        for (seen, end) in &mut self.entries {
            if seen.as_slice() == id {
                // A retry can carry a later signed timestamp for the same ID.
                *end = (*end).max(through);
                return Ok(false);
            }
        }
        if self.entries.len() >= self.limit {
            return Err(Error::Unavailable);
        }
        self.entries.push((id.to_vec(), through));
        Ok(true)
    }
}

/// The exact authenticated bytes, borrowed from the parsed request.
pub struct Delivery<'a> {
    pub id: &'a [u8],
    pub body: &'a [u8],
    pub timestamp: u64,
}

/// Decoded endpoint secrets. Only supply the previous key during rotation.
pub struct Verifier {
    pub current: [u8; 32],
    pub previous: Option<[u8; 32]>,
}

impl Verifier {
    /// Supply trusted Unix seconds and a tolerance of 0..=300 seconds.
    /// Zero requires equality. A successful call consumes the ID immediately.
    pub fn receive<'a>(
        &self,
        req: &'a Request,
        now: u64,
        skew: u64,
        claims: &mut impl Claims,
    ) -> Result<Delivery<'a>, Error> {
        if req.method != b"POST" || req.body.len() > 16384 || skew > 300 {
            return Err(Error::Malformed);
        }
        let id = one(req, b"webhook-id")?;
        let time = one(req, b"webhook-timestamp")?;
        let signatures = one(req, b"webhook-signature")?;
        if id.is_empty()
            || id.len() > 128
            || !id
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || matches!(*b, b'_' | b'-'))
            || time.is_empty()
            || time.len() > 20
            || (time.len() > 1 && time[0] == b'0')
            || !time.iter().all(u8::is_ascii_digit)
            || signatures.len() > 95
        {
            return Err(Error::Malformed);
        }
        let timestamp = std::str::from_utf8(time)
            .ok()
            .and_then(|t| t.parse::<u64>().ok())
            .ok_or(Error::Malformed)?;
        if now.abs_diff(timestamp) > skew {
            return Err(Error::OutsideWindow);
        }
        // 128 ID bytes + two dots + 20 decimal digits + 16 KiB raw body.
        let mut data = [0u8; 16534];
        let mut len = 0;
        for part in [id, b".", time, b".", req.body.as_slice()] {
            data[len..len + part.len()].copy_from_slice(part);
            len += part.len();
        }
        let mut matched = false;
        for item in signatures.split(|b| *b == b' ') {
            let sig: &[u8; 44] = item
                .strip_prefix(b"v1,")
                .and_then(|s| s.try_into().ok())
                .ok_or(Error::Malformed)?;
            // Canonical padded Base64 for exactly 32 bytes.
            if sig[43] != b'='
                || !b"AEIMQUYcgkosw048".contains(&sig[42])
                || !sig[..42]
                    .iter()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(*b, b'+' | b'/'))
            {
                return Err(Error::Malformed);
            }
            for key in [Some(&self.current), self.previous.as_ref()]
                .into_iter()
                .flatten()
            {
                match pack_webhook_v1(key, &data, len, sig) {
                    1 => matched = true,
                    0 => (),
                    _ => return Err(Error::Crypto),
                }
            }
        }
        if !matched {
            return Err(Error::InvalidSignature);
        }
        if !claims.claim(id, now, timestamp.saturating_add(skew))? {
            return Err(Error::Replay);
        }
        Ok(Delivery {
            id,
            body: &req.body,
            timestamp,
        })
    }
}

fn one<'a>(req: &'a Request, name: &[u8]) -> Result<&'a [u8], Error> {
    let mut value = None;
    for (field, bytes) in &req.headers {
        if field.eq_ignore_ascii_case(name) && value.replace(bytes.as_slice()).is_some() {
            return Err(Error::Malformed);
        }
    }
    value.ok_or(Error::Malformed)
}
