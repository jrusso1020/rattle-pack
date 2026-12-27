//! Standalone HTTP/1.1 writer for an already admitted GET or HEAD.
//! This module registers no routes and performs no authentication. See SSE.md.
use super::Shutdown;
use pack_http::Request;
use std::io::{self, ErrorKind, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

const HEAD: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";

pub struct Limits {
    /// Absolute cutoff, shared across production, writes and flushes.
    pub deadline: Instant,
    /// Positive cap on producer calls. No extra poll at the cap.
    pub max_events: usize,
    /// Payload bytes before the data prefix and blank line, at most 65536.
    pub max_event_bytes: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum End {
    Complete,
    EventLimit,
}

#[derive(Debug)]
pub enum Error {
    InvalidInput,
    Cancelled,
    Expired,
    TooLarge,
    InvalidData,
    Producer(io::Error),
    Io(io::Error),
}

/// Producers should check this before blocking and bound their own work.
pub struct Control<'a> {
    stop: &'a Shutdown,
    deadline: Instant,
}

impl Control<'_> {
    pub fn remaining(&self) -> Result<Duration, Error> {
        if self.stop.is_requested() {
            return Err(Error::Cancelled);
        }
        let left = self.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Error::Expired);
        }
        Ok(left)
    }

    fn send(&self, socket: &mut TcpStream, mut bytes: &[u8]) -> Result<(), Error> {
        while !bytes.is_empty() {
            socket
                .set_write_timeout(Some(self.remaining()?))
                .map_err(Error::Io)?;
            let result = socket.write(bytes);
            self.remaining()?;
            match result {
                Ok(0) => return Err(Error::Io(ErrorKind::WriteZero.into())),
                Ok(n) => bytes = &bytes[n..],
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(Error::Io(e)),
            }
        }
        self.remaining()?;
        socket.flush().map_err(Error::Io)?;
        self.remaining()?;
        Ok(())
    }
}

/// Consume the sole socket after caller-owned route and policy checks. The
/// producer returns a single line of UTF-8 data or None for normal completion.
/// An error can follow a partial response. Never send a second response.
pub fn write<F>(
    mut socket: TcpStream,
    request: &Request,
    limits: Limits,
    stop: &Shutdown,
    mut next: F,
) -> Result<End, Error>
where
    F: FnMut(&Control<'_>) -> io::Result<Option<String>>,
{
    if (request.method != b"GET" && request.method != b"HEAD")
        || limits.max_events == 0
        || limits.max_event_bytes > 65536
    {
        return Err(Error::InvalidInput);
    }
    let control = Control {
        stop,
        deadline: limits.deadline,
    };
    control.remaining()?;
    socket.set_nonblocking(false).map_err(Error::Io)?;
    control.send(&mut socket, HEAD)?;
    if request.method == b"HEAD" {
        return Ok(End::Complete);
    }
    for _ in 0..limits.max_events {
        control.remaining()?;
        let item = next(&control);
        control.remaining()?;
        let Some(data) = item.map_err(Error::Producer)? else {
            control.send(&mut socket, b"0\r\n\r\n")?;
            return Ok(End::Complete);
        };
        if data.len() > limits.max_event_bytes {
            return Err(Error::TooLarge);
        }
        if data.contains('\r') || data.contains('\n') {
            return Err(Error::InvalidData);
        }
        let chunk = format!("{:x}\r\ndata: {}\n\n\r\n", data.len() + 8, data);
        control.send(&mut socket, chunk.as_bytes())?;
    }
    control.send(&mut socket, b"0\r\n\r\n")?;
    Ok(End::EventLimit)
}
