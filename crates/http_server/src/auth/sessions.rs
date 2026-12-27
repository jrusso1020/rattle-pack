//! Opt-in OpenSSL 3 bearer sessions.
pub mod cookies;
#[cfg_attr(not(feature = "rust-compat"), path = "sessions/native.rs")]
mod crypto;
use super::Grant;
use crypto::Digest;
use std::time::{SystemTime, UNIX_EPOCH};

/// Secret ASCII bearer value. No Debug, Display or Clone.
pub struct Token([u8; 64]);

impl Token {
    fn encode(random: [u8; 32]) -> Self {
        let mut token = Token([0; 64]);
        let hex = b"0123456789abcdef";
        for (i, byte) in random.iter().enumerate() {
            token.0[2 * i] = hex[(byte >> 4) as usize];
            token.0[2 * i + 1] = hex[(byte & 15) as usize];
        }
        token
    }

    /// Expose only for confidential delivery to the client.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

#[derive(Debug, Eq, PartialEq)]
pub enum Error {
    Clock,
    Crypto,
    InvalidLifetime,
    Full,
}

pub fn unix_seconds() -> Option<u64> {
    Some(SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs())
}

/// Caller-owned, bounded, process-local sessions. Share one authoritative
/// instance per service. Store small principal identifiers, never raw tokens.
pub struct Sessions<P> {
    limit: usize,
    entries: Vec<(Digest, Grant<P>)>,
}

impl<P: Copy> Sessions<P> {
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            entries: Vec::new(),
        }
    }

    /// Issue only after authenticating the principal elsewhere. Lifetime is
    /// in whole seconds. Expired entries are reclaimed on the next issuance.
    pub fn issue(&mut self, principal: P, lifetime: u64) -> Result<Token, Error> {
        let now = unix_seconds().ok_or(Error::Clock)?;
        let expires_at = now
            .checked_add(lifetime)
            .filter(|end| *end > now)
            .ok_or(Error::InvalidLifetime)?;
        self.entries.retain(|(_, grant)| grant.expires_at > now);
        if self.entries.len() >= self.limit {
            return Err(Error::Full);
        }
        let token = crypto::generate()?;
        let digest = Digest::hash(token.as_bytes())?;
        if self.find(&digest).is_some() {
            return Err(Error::Crypto);
        }
        self.entries.push((
            digest,
            Grant {
                principal,
                expires_at,
            },
        ));
        Ok(token)
    }

    /// Pass directly as Protected::verify. Invalid input, any provider
    /// failure, and clock errors all deny access.
    pub fn verify(token: &[u8], store: &Self) -> Option<Grant<P>> {
        if token.len() != 64 {
            return None;
        }
        let index = store.find(&Digest::hash(token).ok()?)?;
        let grant = &store.entries[index].1;
        if unix_seconds()? >= grant.expires_at {
            return None;
        }
        Some(Grant {
            principal: grant.principal,
            expires_at: grant.expires_at,
        })
    }

    /// Remove a single credential. Propagate errors before reporting logout.
    pub fn revoke(&mut self, token: &[u8]) -> Result<bool, Error> {
        if token.len() != 64 {
            return Ok(false);
        }
        if let Some(index) = self.find(&Digest::hash(token)?) {
            self.entries.swap_remove(index);
            return Ok(true);
        }
        Ok(false)
    }

    /// Invalidate every session for a principal without retaining its tokens.
    pub fn revoke_all(&mut self, principal: P) -> usize
    where
        P: Eq,
    {
        let before = self.entries.len();
        self.entries
            .retain(|(_, grant)| grant.principal != principal);
        before - self.entries.len()
    }

    fn find(&self, digest: &Digest) -> Option<usize> {
        let mut found = None;
        for (i, (stored, _)) in self.entries.iter().enumerate() {
            if stored.matches(digest) {
                found = Some(i);
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_lifetime_capacity_and_expiry_fail_closed() {
        let mut store = Sessions::new(1);
        for lifetime in [0, u64::MAX] {
            assert_eq!(store.issue(1, lifetime).err(), Some(Error::InvalidLifetime));
        }
        let token = store.issue(1, 300).unwrap();
        assert_eq!(store.issue(2, 300).err(), Some(Error::Full));
        store.entries[0].1.expires_at = unix_seconds().unwrap();
        assert!(Sessions::verify(token.as_bytes(), &store).is_none());
        let replacement = store.issue(2, 300).unwrap();
        assert_eq!(
            Sessions::verify(replacement.as_bytes(), &store)
                .unwrap()
                .principal,
            2
        );
    }

    #[test]
    fn revocation_is_scoped_to_credential_or_principal() {
        let mut store = Sessions::new(3);
        let first = store.issue(1, 300).unwrap();
        let second = store.issue(1, 300).unwrap();
        let other = store.issue(2, 300).unwrap();
        let mut forged = first.0;
        forged[63] = if forged[63] == b'0' { b'1' } else { b'0' };
        assert!(Sessions::verify(&forged, &store).is_none());
        assert!(!store.revoke(&forged).unwrap());
        assert!(store.revoke(first.as_bytes()).unwrap());
        assert!(Sessions::verify(first.as_bytes(), &store).is_none());
        assert!(Sessions::verify(second.as_bytes(), &store).is_some());
        assert_eq!(store.revoke_all(1), 1);
        assert!(Sessions::verify(second.as_bytes(), &store).is_none());
        assert!(Sessions::verify(other.as_bytes(), &store).is_some());
    }
}
