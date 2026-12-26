//! Bounded synchronous HTTP exchanges to explicitly resolved addresses.
mod resolved;
use pack_http::{
    encode_request_head, valid_authority, validate_response_headers, Request as WireRequest,
    RequestEncodeError, ResponseFieldError, ResponseParser,
};
pub use pack_http::{ContentType, Response, ResponseError, ResponseLimits};
pub use resolved::ResolvedHost;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Method {
    Get,
    Head,
    Post,
    Put,
    Patch,
    Delete,
    Options,
}
impl Method {
    fn bytes(self) -> &'static [u8] {
        match self {
            Self::Get => b"GET",
            Self::Head => b"HEAD",
            Self::Post => b"POST",
            Self::Put => b"PUT",
            Self::Patch => b"PATCH",
            Self::Delete => b"DELETE",
            Self::Options => b"OPTIONS",
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Scheme {
    Http,
    Https,
}
#[derive(Clone)]
pub struct Endpoint {
    address: SocketAddr,
    authority: Vec<u8>,
}
impl std::fmt::Debug for Endpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Endpoint(..)")
    }
}
impl Endpoint {
    /// Resolution/address authorization is caller-owned and outside this client.
    /// HTTPS is rejected before any network activity; no plaintext downgrade.
    pub fn new(scheme: Scheme, address: SocketAddr, authority: &[u8]) -> Result<Self, Error> {
        if scheme == Scheme::Https {
            return Err(error(Kind::UnsupportedTls, Phase::Setup, false));
        }
        if address.port() == 0 || authority.len() > 1024 || !valid_authority(authority) {
            return Err(error(Kind::InvalidEndpoint, Phase::Setup, false));
        }
        Ok(Self {
            address,
            authority: authority.to_vec(),
        })
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub max_request_head: usize,
    pub max_request_body: usize,
    pub response: ResponseLimits,
    pub max_in_flight: usize,
    pub max_informational: usize,
    pub connect_timeout: Duration,
    pub io_timeout: Duration,
    pub timeout: Duration,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            max_request_head: 8192,
            max_request_body: 65536,
            response: ResponseLimits {
                max_head: 8192,
                max_body: 65536,
                max_framing: 8192,
            },
            max_in_flight: 4,
            max_informational: 4,
            connect_timeout: Duration::from_secs(2),
            io_timeout: Duration::from_secs(2),
            timeout: Duration::from_secs(5),
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Setup,
    Resolve,
    Connect,
    Handshake,
    Write,
    Read,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    InvalidLimits,
    InvalidEndpoint,
    UnsupportedTls,
    Resolution,
    Tls,
    Certificate,
    Cancelled,
    RequestTooLarge,
    Build(RequestEncodeError),
    Busy,
    Timeout,
    Io(io::ErrorKind),
    Response(ResponseError),
    TooManyInformational,
    TrailingData,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Error {
    pub kind: Kind,
    pub phase: Phase,
    pub request_may_have_been_sent: bool,
}
fn error(kind: Kind, phase: Phase, sent: bool) -> Error {
    Error {
        kind,
        phase,
        request_may_have_been_sent: sent,
    }
}
fn io_error(failure: io::Error, phase: Phase, sent: bool) -> Error {
    error(
        if failure.kind() == io::ErrorKind::TimedOut || failure.kind() == io::ErrorKind::WouldBlock
        {
            Kind::Timeout
        } else {
            Kind::Io(failure.kind())
        },
        phase,
        sent,
    )
}
pub struct Request {
    wire: WireRequest,
    kind: ContentType,
}
impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Request(..)")
    }
}
impl Request {
    /// Atomic append, with the same 32-field/4096-byte application field bounds.
    pub fn header(&mut self, name: &[u8], value: &[u8]) -> Result<(), Error> {
        if name.len() > 4096 || value.len() > 4096 || self.wire.headers.len() >= 32 {
            return Err(error(Kind::RequestTooLarge, Phase::Setup, false));
        }
        let mut candidate = self.wire.headers.clone();
        candidate.push((name.to_vec(), value.to_vec()));
        validate_response_headers(&candidate).map_err(|e| {
            error(
                Kind::Build(RequestEncodeError::Fields(e)),
                Phase::Setup,
                false,
            )
        })?;
        if name.eq_ignore_ascii_case(b"accept-encoding") || name.eq_ignore_ascii_case(b"expect") {
            return Err(error(
                Kind::Build(RequestEncodeError::Fields(
                    ResponseFieldError::ReservedHeader,
                )),
                Phase::Setup,
                false,
            ));
        }
        self.wire.headers = candidate;
        Ok(())
    }
}
#[derive(Clone)]
pub struct Client {
    limits: Limits,
    active: Arc<AtomicUsize>,
}
struct Permit(Arc<AtomicUsize>);
impl Drop for Permit {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}
impl Client {
    pub fn new(limits: Limits) -> Result<Self, Error> {
        if limits.max_request_head == 0
            || limits.response.max_head == 0
            || limits.response.max_framing == 0
            || limits.max_in_flight == 0
            || limits.max_in_flight > 32
            || limits.max_informational > 16
            || limits.connect_timeout.is_zero()
            || limits.io_timeout.is_zero()
            || limits.timeout.is_zero()
        {
            return Err(error(Kind::InvalidLimits, Phase::Setup, false));
        }
        Ok(Self {
            limits,
            active: Arc::new(AtomicUsize::new(0)),
        })
    }
    pub fn request(
        &self,
        method: Method,
        target: &[u8],
        kind: ContentType,
        body: &[u8],
    ) -> Result<Request, Error> {
        if target.len() > self.limits.max_request_head
            || body.len() > self.limits.max_request_body
            || (method == Method::Head && !body.is_empty())
        {
            return Err(error(Kind::RequestTooLarge, Phase::Setup, false));
        }
        let request = Request {
            wire: WireRequest {
                method: method.bytes().to_vec(),
                target: target.to_vec(),
                body: body.to_vec(),
                close: true,
                headers: Vec::new(),
            },
            kind,
        };
        encode_request_head(
            &request.wire,
            b"localhost",
            kind,
            self.limits.max_request_head,
        )
        .map_err(|e| error(Kind::Build(e), Phase::Setup, false))?;
        Ok(request)
    }
    pub fn get(&self, target: &[u8]) -> Result<Request, Error> {
        self.request(Method::Get, target, ContentType::Binary, &[])
    }
    /// Labels caller-provided JSON bytes, without a duplicate serializer/parser.
    pub fn post_json(&self, target: &[u8], body: &[u8]) -> Result<Request, Error> {
        self.request(Method::Post, target, ContentType::Json, body)
    }
    pub fn in_flight(&self) -> usize {
        self.active.load(Ordering::SeqCst)
    }
    fn permit(&self) -> Result<Permit, Error> {
        let mut active = self.active.load(Ordering::SeqCst);
        for _ in 0..32 {
            if active >= self.limits.max_in_flight {
                return Err(error(Kind::Busy, Phase::Setup, false));
            }
            match self.active.compare_exchange(
                active,
                active + 1,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => return Ok(Permit(self.active.clone())),
                Err(now) => active = now,
            }
        }
        Err(error(Kind::Busy, Phase::Setup, false))
    }
    /// Admit one bounded exchange for a separate transport. This only encodes
    /// HTTP bytes. Authentication and all IO remain the transport's responsibility.
    pub fn prepare<'a>(
        &self,
        authority: &[u8],
        request: &'a Request,
    ) -> Result<Exchange<'a>, Error> {
        let started = Instant::now();
        let _permit = self.permit()?;
        if request.wire.body.len() > self.limits.max_request_body {
            return Err(error(Kind::RequestTooLarge, Phase::Setup, false));
        }
        let head = encode_request_head(
            &request.wire,
            authority,
            request.kind,
            self.limits.max_request_head,
        )
        .map_err(|e| error(Kind::Build(e), Phase::Setup, false))?;
        Ok(Exchange {
            _permit,
            started,
            limits: self.limits,
            head,
            request,
        })
    }
    /// Exactly one TCP connection and one request attempt. Redirects are returned.
    /// All bytes are bounded and owned before returning; the socket always closes.
    pub fn send(&self, endpoint: &Endpoint, request: &Request) -> Result<Response, Error> {
        let exchange = self.prepare(&endpoint.authority, request)?;
        let started = exchange.started;
        let connect = remaining(self.limits, started, Phase::Connect, false)?
            .min(self.limits.connect_timeout);
        let mut stream = TcpStream::connect_timeout(&endpoint.address, connect)
            .map_err(|e| io_error(e, Phase::Connect, false))?;
        let mut sent = false;
        for bytes in [exchange.head.as_slice(), request.wire.body.as_slice()] {
            let mut rest = bytes;
            while !rest.is_empty() {
                stream
                    .set_write_timeout(Some(
                        remaining(self.limits, started, Phase::Write, sent)?
                            .min(self.limits.io_timeout),
                    ))
                    .map_err(|e| io_error(e, Phase::Write, sent))?;
                sent = true;
                match stream.write(rest) {
                    Ok(0) => {
                        return Err(error(
                            Kind::Io(io::ErrorKind::WriteZero),
                            Phase::Write,
                            true,
                        ))
                    }
                    Ok(size) => rest = &rest[size..],
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) => return Err(io_error(e, Phase::Write, true)),
                }
                remaining(self.limits, started, Phase::Write, true)?;
            }
        }
        exchange.receive(|buffer| loop {
            stream
                .set_read_timeout(Some(
                    remaining(self.limits, started, Phase::Read, true)?.min(self.limits.io_timeout),
                ))
                .map_err(|e| io_error(e, Phase::Read, true))?;
            match stream.read(buffer) {
                Ok(size) => return Ok(size),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(io_error(e, Phase::Read, true)),
            };
        })
    }
}

/// Owns an admission slot until dropped, including during response parsing.
pub struct Exchange<'a> {
    _permit: Permit,
    started: Instant,
    limits: Limits,
    head: Vec<u8>,
    request: &'a Request,
}
impl Exchange<'_> {
    pub fn started(&self) -> Instant {
        self.started
    }
    pub fn limits(&self) -> Limits {
        self.limits
    }
    pub fn parts(&self) -> [&[u8]; 2] {
        [&self.head, &self.request.wire.body]
    }

    /// Read one response. The transport must enforce deadlines during each
    /// read and return zero only on authenticated EOF for secure transports.
    pub fn receive(
        self,
        mut read: impl FnMut(&mut [u8]) -> Result<usize, Error>,
    ) -> Result<Response, Error> {
        let started = self.started;
        let request = self.request;
        let mut parser = ResponseParser::new(self.limits.response, request.wire.method == b"HEAD");
        let mut informational = 0;
        let mut buffer = [0u8; 4096];
        loop {
            let size = read(&mut buffer)?;
            if size > buffer.len() {
                return Err(error(
                    Kind::Io(io::ErrorKind::InvalidData),
                    Phase::Read,
                    true,
                ));
            }
            remaining(self.limits, started, Phase::Read, true)?;
            if size == 0 {
                let response = parser
                    .finish()
                    .map_err(|e| error(Kind::Response(e), Phase::Read, true))?;
                remaining(self.limits, started, Phase::Read, true)?;
                return Ok(response);
            }
            let mut rest = &buffer[..size];
            while !rest.is_empty() {
                let (used, response) = parser
                    .push(rest)
                    .map_err(|e| error(Kind::Response(e), Phase::Read, true))?;
                rest = &rest[used..];
                if let Some(response) = response {
                    if response.status < 200 {
                        informational += 1;
                        if informational > self.limits.max_informational {
                            return Err(error(Kind::TooManyInformational, Phase::Read, true));
                        }
                        parser = ResponseParser::new(
                            self.limits.response,
                            request.wire.method == b"HEAD",
                        );
                    } else {
                        if !rest.is_empty() {
                            return Err(error(Kind::TrailingData, Phase::Read, true));
                        }
                        remaining(self.limits, started, Phase::Read, true)?;
                        return Ok(response);
                    }
                }
            }
        }
    }
}
fn remaining(
    limits: Limits,
    started: Instant,
    phase: Phase,
    sent: bool,
) -> Result<Duration, Error> {
    let remaining = limits
        .timeout
        .checked_sub(started.elapsed())
        .filter(|d| !d.is_zero())
        .ok_or_else(|| error(Kind::Timeout, phase, sent))?;
    Ok(remaining)
}
#[cfg(test)]
mod tests;
