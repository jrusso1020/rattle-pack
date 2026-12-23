//! Caller-supplied resolution snapshots; this module performs no name lookup.
use super::{error, Endpoint, Error, Kind, Phase, Scheme};
use std::net::{IpAddr, SocketAddr};

/// An owned, ordered snapshot of at most eight addresses for one ASCII DNS host.
/// This validates syntax and bounds, not DNS authenticity or address authorization.
/// The caller owns lookup deadlines, freshness and destination policy.
#[derive(Clone)]
pub struct ResolvedHost {
    host: Vec<u8>,
    addresses: Vec<IpAddr>,
}
impl std::fmt::Debug for ResolvedHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ResolvedHost(..)")
    }
}
impl ResolvedHost {
    /// Accepts ASCII DNS labels only: no IP literals, port, trailing dot, IDNA,
    /// user information, URI syntax or search suffix expansion. Case is preserved.
    /// Excess addresses are rejected rather than silently truncating the answer.
    pub fn new(host: &[u8], addresses: &[IpAddr]) -> Result<Self, Error> {
        if !valid_host(host) || addresses.is_empty() || addresses.len() > 8 {
            return Err(error(Kind::InvalidEndpoint, Phase::Setup, false));
        }
        Ok(Self {
            host: host.to_vec(),
            addresses: addresses.to_vec(),
        })
    }
    pub fn addresses(&self) -> &[IpAddr] {
        &self.addresses
    }
    /// Select exactly one address; the client never tries another automatically.
    /// Non-default ports appear in Host. HTTPS fails before endpoint construction.
    /// This method is not certificate validation and cannot enable TLS.
    pub fn endpoint(&self, scheme: Scheme, port: u16, index: usize) -> Result<Endpoint, Error> {
        if scheme == Scheme::Https {
            return Err(error(Kind::UnsupportedTls, Phase::Setup, false));
        }
        if port == 0 || index >= self.addresses.len() {
            return Err(error(Kind::InvalidEndpoint, Phase::Setup, false));
        }
        let mut authority = self.host.clone();
        if port != 80 {
            authority.extend_from_slice(format!(":{port}").as_bytes());
        }
        Endpoint::new(
            scheme,
            SocketAddr::new(self.addresses[index], port),
            &authority,
        )
    }
}
fn valid_host(host: &[u8]) -> bool {
    if host.is_empty() || host.len() > 253 || host.iter().all(|b| b.is_ascii_digit() || *b == b'.')
    {
        return false;
    }
    host.split(|b| *b == b'.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && label[0].is_ascii_alphanumeric()
            && label[label.len() - 1].is_ascii_alphanumeric()
            && label
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || *b == b'-')
    })
}
