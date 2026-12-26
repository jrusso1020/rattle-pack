//! The complete foreign boundary. Handles are private, zero-initialized,
//! never copied or exposed, and destroyed exactly once by Drop. Only C
//! interprets them. No borrowed buffer pointer survives an operation.
use super::{failure, Budget, Error, Instant, IpAddr, Kind, Origin, Phase};
#[repr(C)]
pub(super) struct Roots {
    ctx: usize,
}
#[repr(C)]
pub(super) struct Session {
    ssl: usize,
    fd: i32,
}

unsafe extern "C" {
    safe fn pack_tls_roots(r: &mut Roots, path: &[u8; 4096]) -> i32;
    safe fn pack_tls_free_roots(r: &mut Roots);
    safe fn pack_tls_start(
        s: &mut Session,
        r: &Roots,
        name: &[u8; 254],
        ip: &[u8; 16],
        family: i32,
        port: u16,
    ) -> i32;
    safe fn pack_tls_connected(s: &mut Session, ms: i32) -> i32;
    safe fn pack_tls_step(s: &mut Session, op: i32, buf: &mut [u8; 4096], len: i32, ms: i32)
        -> i32;
    safe fn pack_tls_close(s: &mut Session);
}
const AGAIN: i32 = -3;
const CERTIFICATE: i32 = -2;

impl Drop for Roots {
    fn drop(&mut self) {
        pack_tls_free_roots(self);
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        pack_tls_close(self);
    }
}
impl Roots {
    pub(super) fn load(file: &str) -> Result<Self, Error> {
        let mut path = [0; 4096];
        let mut roots = Roots { ctx: 0 };
        if file.is_empty() || file.len() >= path.len() || file.as_bytes().contains(&0) {
            return Err(failure(Kind::Tls, Phase::Setup, false));
        }
        path[..file.len()].copy_from_slice(file.as_bytes());
        if pack_tls_roots(&mut roots, &path) != 0 {
            return Err(failure(Kind::Tls, Phase::Setup, false));
        }
        Ok(roots)
    }

    pub(super) fn connect(&self, origin: &Origin, budget: &Budget<'_>) -> Result<Session, Error> {
        let mut session = Session { ssl: 0, fd: -1 };
        let mut ip = [0; 16];
        let family = match origin.address {
            IpAddr::V4(v) => {
                ip[..4].copy_from_slice(&v.octets());
                4
            }
            IpAddr::V6(v) => {
                ip = v.octets();
                6
            }
        };
        let start = Instant::now();
        let check = || budget.check(Phase::Connect, false, start, budget.limits.connect_timeout);
        check()?;
        let mut rc = pack_tls_start(&mut session, self, &origin.name, &ip, family, origin.port);
        while rc == AGAIN {
            rc = pack_tls_connected(&mut session, check()?);
        }
        check()?;
        if rc != 0 {
            return Err(failure(Kind::Tls, Phase::Connect, false));
        }
        session.step(Phase::Handshake, false, &mut [0; 4096], 1, budget)?;
        Ok(session)
    }
}
impl Session {
    fn step(
        &mut self,
        phase: Phase,
        mut sent: bool,
        buf: &mut [u8; 4096],
        len: usize,
        budget: &Budget<'_>,
    ) -> Result<usize, Error> {
        let start = Instant::now();
        let (op, limit) = match phase {
            Phase::Handshake => (0, budget.limits.connect_timeout),
            Phase::Write => (1, budget.limits.io_timeout),
            _ => (2, budget.limits.io_timeout),
        };
        loop {
            let ms = budget.check(phase, sent, start, limit)?;
            sent = sent || phase == Phase::Write;
            let rc = pack_tls_step(self, op, buf, len as i32, ms);
            budget.check(phase, sent, start, limit)?;
            if rc == AGAIN {
                continue;
            }
            if rc < 0 || rc as usize > len || (rc == 0 && phase != Phase::Read) {
                let kind = if rc == CERTIFICATE {
                    Kind::Certificate
                } else {
                    Kind::Tls
                };
                return Err(failure(kind, phase, sent));
            }
            return Ok(rc as usize);
        }
    }

    pub(super) fn write(
        &mut self,
        bytes: &[u8],
        budget: &Budget<'_>,
        sent: bool,
    ) -> Result<(), Error> {
        let mut buf = [0; 4096];
        buf[..bytes.len()].copy_from_slice(bytes);
        // SSL_MODE_ENABLE_PARTIAL_WRITE is off. Never replay a short write.
        if self.step(Phase::Write, sent, &mut buf, bytes.len(), budget)? != bytes.len() {
            return Err(failure(Kind::Tls, Phase::Write, true));
        }
        Ok(())
    }
    pub(super) fn read(&mut self, bytes: &mut [u8], budget: &Budget<'_>) -> Result<usize, Error> {
        let mut buf = [0; 4096];
        let n = self.step(Phase::Read, true, &mut buf, bytes.len().min(4096), budget)?;
        bytes[..n].copy_from_slice(&buf[..n]);
        Ok(n)
    }
}
