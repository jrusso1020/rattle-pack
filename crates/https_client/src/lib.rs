//! Opt-in HTTPS to one explicitly authorized address, using OpenSSL 3.
mod bridge;
mod resolver;
pub use pack_http_client::{
    Client, ContentType, Error, Kind, Limits, Method, Phase, Request, Response,
};
use pack_http_client::{Exchange, ResolvedHost};
pub use resolver::Resolver;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

fn failure(kind: Kind, phase: Phase, sent: bool) -> Error {
    Error {
        kind,
        phase,
        request_may_have_been_sent: sent,
    }
}

/// A strict HTTPS origin, bound by the caller to one IP. No path or query here.
pub struct Origin {
    name: [u8; 254],
    authority: Vec<u8>,
    address: IpAddr,
    port: u16,
}
impl Origin {
    pub fn new(url: &[u8], addresses: &[IpAddr], index: usize) -> Result<Self, Error> {
        let invalid = failure(Kind::InvalidEndpoint, Phase::Setup, false);
        if url.len() > 267 || !url.starts_with(b"https://") {
            return Err(invalid);
        }
        let authority = &url[8..];
        let mut fields = authority.split(|b| *b == b':');
        let host = fields.next().ok_or(invalid)?;
        let resolved = ResolvedHost::new(host, addresses)?;
        let address = *resolved.addresses().get(index).ok_or(invalid)?;
        let port = match fields.next() {
            None => 443,
            Some(digits) => {
                if digits.is_empty()
                    || digits.len() > 5
                    || digits[0] == b'0'
                    || !digits.iter().all(|b| b.is_ascii_digit())
                    || fields.next().is_some()
                {
                    return Err(invalid);
                }
                std::str::from_utf8(digits)
                    .map_err(|_| invalid)?
                    .parse::<u16>()
                    .map_err(|_| invalid)?
            }
        };
        let mut name = [0; 254];
        name[..host.len()].copy_from_slice(host);
        Ok(Self {
            name,
            authority: authority.to_vec(),
            address,
            port,
        })
    }
}

/// One-way cancellation. Share with a controller using Arc.
#[derive(Default)]
pub struct Cancellation(AtomicBool);
impl Cancellation {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

struct Budget<'a> {
    started: Instant,
    limits: Limits,
    cancel: &'a Cancellation,
}
impl Budget<'_> {
    fn check(
        &self,
        phase: Phase,
        sent: bool,
        start: Instant,
        limit: Duration,
    ) -> Result<i32, Error> {
        if self.cancel.0.load(Ordering::SeqCst) {
            return Err(failure(Kind::Cancelled, phase, sent));
        }
        let left = self
            .limits
            .timeout
            .saturating_sub(self.started.elapsed())
            .min(limit.saturating_sub(start.elapsed()));
        if left.is_zero() {
            return Err(failure(Kind::Timeout, phase, sent));
        }
        // Poll for at most 20 ms so cancellation also interrupts an idle peer.
        Ok(left.as_millis().clamp(1, 20) as i32)
    }
}

/// Load an explicit local PEM trust bundle once, outside network deadlines.
pub struct HttpsClient {
    http: Client,
    roots: bridge::Roots,
}
impl HttpsClient {
    pub fn new(http: Client, ca_file: &str) -> Result<Self, Error> {
        Ok(Self {
            http,
            roots: bridge::Roots::load(ca_file)?,
        })
    }
    /// One connection, no replay. Reconcile uncertain writes before retrying.
    pub fn send(
        &self,
        origin: &Origin,
        request: &Request,
        cancel: &Cancellation,
    ) -> Result<Response, Error> {
        let exchange = self.http.prepare(&origin.authority, request)?;
        let budget = Budget {
            started: exchange.started(),
            limits: exchange.limits(),
            cancel,
        };
        self.transmit(origin, exchange, budget)
    }

    /// Resolve and authorize one address within the same admission and total
    /// budget as the TLS request. The DNS response cannot change the identity.
    pub fn send_resolved(
        &self,
        url: &[u8],
        resolver: &Resolver,
        request: &Request,
        cancel: &Cancellation,
    ) -> Result<Response, Error> {
        let mut origin = Origin::new(url, resolver.allowed(), 0)?;
        let exchange = self.http.prepare(&origin.authority, request)?;
        let budget = Budget {
            started: exchange.started(),
            limits: exchange.limits(),
            cancel,
        };
        let host = origin.authority.split(|b| *b == b':').next().unwrap();
        origin.address = resolver.lookup(host, &budget)?;
        self.transmit(&origin, exchange, budget)
    }

    fn transmit(
        &self,
        origin: &Origin,
        exchange: Exchange<'_>,
        budget: Budget<'_>,
    ) -> Result<Response, Error> {
        let mut session = self.roots.connect(origin, &budget)?;
        let mut sent = false;
        for part in exchange.parts() {
            for chunk in part.chunks(4096) {
                session.write(chunk, &budget, sent)?;
                sent = true;
            }
        }
        let response = exchange.receive(|buf| session.read(buf, &budget))?;
        budget.check(Phase::Read, true, budget.started, budget.limits.timeout)?;
        Ok(response)
    }
}
