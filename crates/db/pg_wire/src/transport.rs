//! The trusted local proxy owns TLS. No raw remote TCP or protocol downgrade.
use super::{io_timeout, Error};
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
#[cfg(unix)]
use std::os::unix::net::UnixStream;
#[cfg(unix)]
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone)]
pub(super) enum Endpoint {
    Loopback(u16),
    #[cfg(unix)]
    Proxy(Arc<String>),
}

pub(super) enum Stream {
    Tcp(TcpStream),
    #[cfg(unix)]
    Unix(UnixStream),
}

impl Endpoint {
    pub fn open(&self) -> Result<Stream, Error> {
        let timeout = io_timeout();
        match self {
            Self::Loopback(port) => {
                let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), *port);
                let stream =
                    TcpStream::connect_timeout(&addr, timeout).map_err(|_| Error::Unavailable)?;
                stream
                    .set_read_timeout(Some(timeout))
                    .map_err(|_| Error::Unavailable)?;
                stream
                    .set_write_timeout(Some(timeout))
                    .map_err(|_| Error::Unavailable)?;
                Ok(Stream::Tcp(stream))
            }
            #[cfg(unix)]
            Self::Proxy(path) => {
                let stream = UnixStream::connect(path.as_str()).map_err(|_| Error::Unavailable)?;
                stream
                    .set_read_timeout(Some(timeout))
                    .map_err(|_| Error::Unavailable)?;
                stream
                    .set_write_timeout(Some(timeout))
                    .map_err(|_| Error::Unavailable)?;
                Ok(Stream::Unix(stream))
            }
        }
    }
}

impl Stream {
    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        match self {
            Self::Tcp(s) => s.set_read_timeout(timeout),
            #[cfg(unix)]
            Self::Unix(s) => s.set_read_timeout(timeout),
        }
    }
}

impl Read for Stream {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Tcp(s) => s.read(bytes),
            #[cfg(unix)]
            Self::Unix(s) => s.read(bytes),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match self {
            Self::Tcp(s) => s.write(bytes),
            #[cfg(unix)]
            Self::Unix(s) => s.write(bytes),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Tcp(s) => s.flush(),
            #[cfg(unix)]
            Self::Unix(s) => s.flush(),
        }
    }
}
