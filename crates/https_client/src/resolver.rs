//! Direct A or AAAA answers from a trusted loopback DNS stub, TCP only.
//! Each socket carries exactly one DNS transaction. No search list or cache.
use super::{failure, Budget, Duration, Error, Instant, IpAddr, Kind, Phase};
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};

fn rejected() -> Error {
    failure(Kind::Resolution, Phase::Resolve, false)
}

pub struct Resolver {
    server: SocketAddr,
    allowed: Vec<IpAddr>,
    timeout: Duration,
}
impl Resolver {
    /// One explicit loopback nameserver. The 1–8 permitted destinations must
    /// share a family, which determines the single question type.
    pub fn new(server: SocketAddr, allowed: &[IpAddr], timeout: Duration) -> Result<Self, Error> {
        if !server.ip().is_loopback()
            || server.port() == 0
            || timeout.is_zero()
            || allowed.is_empty()
            || allowed.len() > 8
            || allowed
                .iter()
                .any(|ip| ip.is_ipv4() != allowed[0].is_ipv4())
        {
            return Err(failure(Kind::InvalidEndpoint, Phase::Setup, false));
        }
        Ok(Self {
            server,
            allowed: allowed.to_vec(),
            timeout,
        })
    }

    pub(super) fn allowed(&self) -> &[IpAddr] {
        &self.allowed
    }

    pub(super) fn lookup(&self, host: &[u8], budget: &Budget<'_>) -> Result<IpAddr, Error> {
        let start = Instant::now();
        let tick = || {
            budget
                .check(Phase::Resolve, false, start, self.timeout)
                .map(|ms| Duration::from_millis(ms as u64))
        };
        // One local dial, capped to one cancellation slice. Do not reconnect.
        let result = TcpStream::connect_timeout(&self.server, tick()?);
        tick()?;
        let mut socket = result.map_err(|e| match e.kind() {
            ErrorKind::TimedOut | ErrorKind::WouldBlock => {
                failure(Kind::Timeout, Phase::Resolve, false)
            }
            _ => rejected(),
        })?;
        let qtype = if self.allowed[0].is_ipv4() { 1 } else { 28 };
        // The local port also distinguishes transactions on successive sockets.
        let id = socket
            .local_addr()
            .map_err(|_| rejected())?
            .port()
            .to_be_bytes();
        let mut query = vec![0, 0, id[0], id[1], 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        for label in host.split(|b| *b == b'.') {
            query.push(label.len() as u8);
            query.extend_from_slice(label);
        }
        query.extend_from_slice(&[0, 0, qtype, 0, 1]);
        let length = (query.len() - 2) as u16;
        query[..2].copy_from_slice(&length.to_be_bytes());

        let mut rest = query.as_slice();
        while !rest.is_empty() {
            socket
                .set_write_timeout(Some(tick()?))
                .map_err(|_| rejected())?;
            match socket.write(rest) {
                Ok(0) => return Err(rejected()),
                Ok(n) => rest = &rest[n..],
                Err(e) if transient(e.kind()) => continue,
                Err(_) => return Err(rejected()),
            }
        }
        let mut read = |mut buf: &mut [u8]| -> Result<(), Error> {
            while !buf.is_empty() {
                socket
                    .set_read_timeout(Some(tick()?))
                    .map_err(|_| rejected())?;
                match socket.read(buf) {
                    Ok(0) => return Err(rejected()),
                    Ok(n) => buf = &mut buf[n..],
                    Err(e) if transient(e.kind()) => continue,
                    Err(_) => return Err(rejected()),
                }
            }
            Ok(())
        };
        let mut prefix = [0; 2];
        read(&mut prefix)?;
        let mut response = [0; 4096];
        let frame = response
            .get_mut(..usize::from(u16::from_be_bytes(prefix)))
            .ok_or_else(rejected)?;
        read(frame)?;
        tick()?;
        let address = answer(frame, &query[2..], qtype, &self.allowed).ok_or_else(rejected)?;
        tick()?;
        Ok(address)
    }
}
fn transient(kind: ErrorKind) -> bool {
    matches!(
        kind,
        ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted
    )
}

// Require an exact echoed question, QR, standard opcode, no truncation or
// error, 1–8 direct IN records, and no authority/additional sections. Support
// only literal owner names or a pointer directly to the question at offset 12.
fn answer(packet: &[u8], query: &[u8], qtype: u8, allowed: &[IpAddr]) -> Option<IpAddr> {
    if packet.len() < query.len()
        || packet[..2] != query[..2]
        || packet[2] & 0xfa != 0x80
        || packet[3] & 0x4f != 0
        || packet[4..7] != [0, 1, 0]
        || packet[7] == 0
        || packet[7] > 8
        || packet[8..12] != [0; 4]
        || packet[12..query.len()] != query[12..]
    {
        return None;
    }
    let owner = &query[12..query.len() - 4];
    let mut rest = &packet[query.len()..];
    let mut selected = None;
    for _ in 0..packet[7] {
        rest = if rest.starts_with(&[0xc0, 12]) {
            &rest[2..]
        } else if rest.starts_with(owner) {
            &rest[owner.len()..]
        } else {
            return None;
        };
        if rest.len() < 10 || rest[..4] != [0, qtype, 0, 1] {
            return None;
        }
        let len = if qtype == 1 { 4 } else { 16 };
        if rest[8..10] != [0, len as u8] || rest.len() < 10 + len {
            return None;
        }
        let ip = if len == 4 {
            let mut bytes = [0; 4];
            bytes.copy_from_slice(&rest[10..14]);
            IpAddr::from(bytes)
        } else {
            let mut bytes = [0; 16];
            bytes.copy_from_slice(&rest[10..26]);
            IpAddr::from(bytes)
        };
        if selected.is_none() && allowed.contains(&ip) {
            selected = Some(ip);
        }
        rest = &rest[10 + len..];
    }
    if rest.is_empty() {
        selected
    } else {
        None
    }
}
