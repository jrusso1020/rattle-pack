//! Bounded sequential serving. Cancellation is cooperative, never a forced abort.
use super::{encode_response, Handler, ParseError, RequestParser, Response, Status};
use std::io::{self, ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Default)]
pub struct Shutdown {
    requested: Arc<AtomicBool>,
}

impl Shutdown {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn request(&self) {
        self.requested.store(true, Ordering::SeqCst);
    }
    pub fn is_requested(&self) -> bool {
        self.requested.load(Ordering::SeqCst)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ConnectionLimits {
    pub max_head: usize,
    pub max_body: usize,
    pub max_response_body: usize,
    pub max_requests: usize,
}

impl Default for ConnectionLimits {
    fn default() -> Self {
        Self {
            max_head: 8192,
            max_body: 256,
            max_response_body: 256,
            max_requests: 16,
        }
    }
}

impl ConnectionLimits {
    fn valid(self) -> bool {
        self.max_head > 0 && self.max_requests > 0
    }
}

#[derive(Debug)]
pub enum ServeError<E> {
    InvalidLimits,
    Io(io::Error),
    Handler(E),
    ResponseTooLarge,
    ResponseFields(super::ResponseFieldError),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConnectionEnd {
    Eof,
    RequestedClose,
    RequestBudget,
    Shutdown,
    Rejected(ParseError),
}

#[derive(Debug, Eq, PartialEq)]
pub struct ConnectionReport {
    pub requests: usize,
    pub end: ConnectionEnd,
}

fn report(requests: usize, end: ConnectionEnd) -> ConnectionReport {
    ConnectionReport { requests, end }
}

fn send<T: Write>(
    transport: &mut T,
    status: Status,
    body: &[u8],
    close: bool,
    head: bool,
) -> io::Result<()> {
    transport.write_all(&encode_response(status, body, close, head))?;
    transport.flush()
}

/// Serve one transport. Discard it after return (especially after any error).
/// Generic I/O and handlers must terminate; the loopback adapter installs timeouts.
/// A declined request becomes an empty 404. Typed handler errors are not serialized.
pub fn serve_connection<T: Read + Write, C, E, H: Handler<C, E>>(
    transport: &mut T,
    handler: &H,
    context: &mut C,
    limits: ConnectionLimits,
    shutdown: &Shutdown,
) -> Result<ConnectionReport, ServeError<E>> {
    let mut io = transport;
    connection(&mut io, handler, context, limits, shutdown)
}

// Only the TCP adapter uses this hook. Generic callers retain ordinary I/O.
trait RequestIo: Read + Write {
    fn check(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn next_request(&mut self) {}
}
impl<T: Read + Write> RequestIo for &mut T {}

fn connection<T: RequestIo, C, E, H: Handler<C, E>>(
    transport: &mut T,
    handler: &H,
    context: &mut C,
    limits: ConnectionLimits,
    shutdown: &Shutdown,
) -> Result<ConnectionReport, ServeError<E>> {
    if !limits.valid() {
        return Err(ServeError::InvalidLimits);
    }
    let mut parser = RequestParser::new(limits.max_head, limits.max_body);
    let mut buffer = [0; 4096];
    let mut requests = 0;
    loop {
        if shutdown.is_requested() {
            return Ok(report(requests, ConnectionEnd::Shutdown));
        }
        let size = match transport.read(&mut buffer) {
            Ok(0) => {
                if shutdown.is_requested() {
                    return Ok(report(requests, ConnectionEnd::Shutdown));
                }
                if let Err(error) = parser.finish() {
                    send(transport, error.status(), b"", true, false).map_err(ServeError::Io)?;
                    return Ok(report(requests, ConnectionEnd::Rejected(error)));
                }
                return Ok(report(requests, ConnectionEnd::Eof));
            }
            Ok(size) => size,
            Err(error) => {
                if shutdown.is_requested() {
                    return Ok(report(requests, ConnectionEnd::Shutdown));
                }
                if error.kind() == ErrorKind::Interrupted {
                    continue;
                }
                return Err(ServeError::Io(error));
            }
        };
        let mut rest = &buffer[..size];
        while !rest.is_empty() {
            if shutdown.is_requested() {
                return Ok(report(requests, ConnectionEnd::Shutdown));
            }
            let (used, request) = match parser.push(rest) {
                Ok(result) => result,
                Err(error) => {
                    send(transport, error.status(), b"", true, false).map_err(ServeError::Io)?;
                    return Ok(report(requests, ConnectionEnd::Rejected(error)));
                }
            };
            if used == 0 {
                return Err(ServeError::Io(io::Error::new(
                    ErrorKind::InvalidData,
                    "parser made no progress",
                )));
            }
            rest = &rest[used..];
            if let Some(request) = request {
                // Cancellation may have arrived while the parser collected this request.
                if shutdown.is_requested() {
                    return Ok(report(requests, ConnectionEnd::Shutdown));
                }
                transport.check().map_err(ServeError::Io)?;
                requests += 1;
                let response = handler
                    .handle(&request, &[], context)
                    .map_err(ServeError::Handler)?
                    .unwrap_or_else(|| Response::new(Status::NotFound, Vec::new()));
                transport.check().map_err(ServeError::Io)?;
                if response.body.len() > limits.max_response_body {
                    return Err(ServeError::ResponseTooLarge);
                }
                let stopping = shutdown.is_requested();
                let exhausted = requests >= limits.max_requests;
                let close = request.close || stopping || exhausted;
                let head = request.method == b"HEAD";
                let wire = response
                    .encode(close, head)
                    .map_err(ServeError::ResponseFields)?;
                transport.write_all(&wire).map_err(ServeError::Io)?;
                transport.flush().map_err(ServeError::Io)?;
                if stopping {
                    return Ok(report(requests, ConnectionEnd::Shutdown));
                }
                if exhausted {
                    return Ok(report(requests, ConnectionEnd::RequestBudget));
                }
                if request.close {
                    return Ok(report(requests, ConnectionEnd::RequestedClose));
                }
                transport.next_request();
            }
        }
    }
}

// Separate the arithmetic from the clock so expiry boundaries need no sleeps.
fn remaining(limit: Duration, elapsed: Duration, per_op: Duration) -> io::Result<Duration> {
    match limit.checked_sub(elapsed) {
        Some(left) if !left.is_zero() => Ok(left.min(per_op)),
        _ => Err(io::Error::new(
            ErrorKind::TimedOut,
            "request I/O deadline expired",
        )),
    }
}

/// A blocking TCP stream for callers that own their HTTP request loop.
/// Construct immediately after accept. Drop on any error or incomplete response.
pub struct RequestStream {
    stream: TcpStream,
    deadline: Option<(Instant, Duration)>,
    per_op: Duration,
}

impl RequestStream {
    /// Both durations must be positive. None keeps only the per-operation cap.
    pub fn new(stream: TcpStream, per_op: Duration, timeout: Option<Duration>) -> io::Result<Self> {
        if per_op.is_zero() || timeout.is_some_and(|d| d.is_zero()) {
            return Err(ErrorKind::InvalidInput.into());
        }
        let deadline = timeout.map(|limit| (Instant::now(), limit));
        stream.set_nonblocking(false)?;
        if deadline.is_none() {
            stream.set_read_timeout(Some(per_op))?;
            stream.set_write_timeout(Some(per_op))?;
        }
        Ok(Self {
            stream,
            deadline,
            per_op,
        })
    }

    /// Check before dispatching a buffered request. Reads and writes check themselves.
    pub fn check_deadline(&self) -> io::Result<()> {
        if let Some((started, limit)) = self.deadline {
            remaining(limit, started.elapsed(), self.per_op)?;
        }
        Ok(())
    }

    /// Call only after successfully flushing a complete response.
    pub fn next_request(&mut self) {
        if let Some((started, _)) = &mut self.deadline {
            *started = Instant::now();
        }
    }

    fn completed<T>(&self, result: io::Result<T>) -> io::Result<T> {
        self.check_deadline()?;
        result
    }
}

impl Read for RequestStream {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        if let Some((started, limit)) = self.deadline {
            let budget = remaining(limit, started.elapsed(), self.per_op)?;
            self.stream.set_read_timeout(Some(budget))?;
        }
        let result = self.stream.read(bytes);
        self.completed(result)
    }
}
impl Write for RequestStream {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if let Some((started, limit)) = self.deadline {
            let budget = remaining(limit, started.elapsed(), self.per_op)?;
            self.stream.set_write_timeout(Some(budget))?;
        }
        let result = self.stream.write(bytes);
        self.completed(result)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.check_deadline()?;
        let result = self.stream.flush();
        self.completed(result)
    }
}
impl RequestIo for RequestStream {
    fn check(&mut self) -> io::Result<()> {
        self.check_deadline()
    }
    fn next_request(&mut self) {
        RequestStream::next_request(self);
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ServerLimits {
    pub connection: ConnectionLimits,
    pub max_connections: usize,
    pub io_timeout: Duration,
    pub accept_poll: Duration,
}

impl Default for ServerLimits {
    fn default() -> Self {
        Self {
            connection: ConnectionLimits::default(),
            max_connections: 16,
            io_timeout: Duration::from_secs(5),
            accept_poll: Duration::from_millis(10),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ServerEnd {
    Shutdown,
    ConnectionBudget,
}

#[derive(Debug, Eq, PartialEq)]
pub struct ServerReport {
    pub connections: usize,
    pub requests: usize,
    pub end: ServerEnd,
}

/// Owns an IPv4 loopback listener. Dropping it or returning from serve closes it.
pub struct LoopbackServer {
    listener: TcpListener,
}

impl LoopbackServer {
    /// Port 0 requests a disposable OS-assigned port. Successful bind is readiness.
    pub fn bind(port: u16) -> io::Result<Self> {
        let listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port))?;
        Ok(Self { listener })
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// Sequential and fail-fast: an I/O or application error stops the server.
    /// Shutdown is observed at accept/request boundaries and after timed I/O returns.
    pub fn serve<C, E, H: Handler<C, E>>(
        self,
        handler: &H,
        context: &mut C,
        limits: ServerLimits,
        shutdown: &Shutdown,
    ) -> Result<ServerReport, ServeError<E>> {
        self.serve_inner(handler, context, limits, shutdown, None)
    }

    /// Opt in to a whole-request I/O budget, including idle time and handler time.
    /// Starts after accept and resets after each successful response flush, including
    /// buffered pipelines. Bounds socket I/O by min(remaining, io_timeout).
    /// Synchronous handlers cannot be preempted; a late response is not written.
    /// Expiry is Io(TimedOut), and this fail-fast server drops the connection.
    pub fn serve_with_request_timeout<C, E, H: Handler<C, E>>(
        self,
        handler: &H,
        context: &mut C,
        limits: ServerLimits,
        shutdown: &Shutdown,
        request_timeout: Duration,
    ) -> Result<ServerReport, ServeError<E>> {
        self.serve_inner(handler, context, limits, shutdown, Some(request_timeout))
    }

    fn serve_inner<C, E, H: Handler<C, E>>(
        self,
        handler: &H,
        context: &mut C,
        limits: ServerLimits,
        shutdown: &Shutdown,
        request_timeout: Option<Duration>,
    ) -> Result<ServerReport, ServeError<E>> {
        if !limits.connection.valid()
            || limits.max_connections == 0
            || limits.io_timeout.is_zero()
            || limits.accept_poll.is_zero()
            || request_timeout.is_some_and(|duration| duration.is_zero())
        {
            return Err(ServeError::InvalidLimits);
        }
        self.listener
            .set_nonblocking(true)
            .map_err(ServeError::Io)?;
        let mut connections = 0;
        let mut requests = 0;
        loop {
            if shutdown.is_requested() {
                return Ok(ServerReport {
                    connections,
                    requests,
                    end: ServerEnd::Shutdown,
                });
            }
            if connections >= limits.max_connections {
                return Ok(ServerReport {
                    connections,
                    requests,
                    end: ServerEnd::ConnectionBudget,
                });
            }
            let stream = match self.listener.accept() {
                Ok((stream, _)) => stream,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    std::thread::sleep(limits.accept_poll);
                    continue;
                }
                Err(error) => return Err(ServeError::Io(error)),
            };
            let mut transport = RequestStream::new(stream, limits.io_timeout, request_timeout)
                .map_err(ServeError::Io)?;
            connections += 1;
            let result = connection(
                &mut transport,
                handler,
                context,
                limits.connection,
                shutdown,
            )?;
            requests += result.requests;
        }
    }
}

#[cfg(test)]
mod tests;

mod concurrent;
pub use concurrent::{ConcurrentFailure, ConcurrentReport};
