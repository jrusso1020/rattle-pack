//! Single-row PostgreSQL v3 extended queries for isolated loopback development.
//! Only non-password authentication on a private loopback is supported.

#[cfg_attr(feature = "rust-compat", path = "rust_compat.rs")]
mod verified;

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::time::Duration;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    InvalidInput,
    Unavailable,
    UnsupportedAuthentication,
    Rejected,
    Protocol,
    TooManyRows,
}

/// Raw text fields in column order. SQL NULL is distinct from an empty field.
pub type Row = Vec<Option<Vec<u8>>>;

/// Connection settings. Each query gets a fresh session, with no retries.
pub struct LocalRepo<'a> {
    port: u16,
    database: &'a str,
    user: &'a str,
}

impl<'a> LocalRepo<'a> {
    pub fn new(port: u16, database: &'a str, user: &'a str) -> Result<Self, Error> {
        if port == 0 || !valid_name(user) || !valid_name(database) {
            return Err(Error::InvalidInput);
        }
        Ok(Self {
            port,
            database,
            user,
        })
    }

    /// Use a fixed SQL statement with $1, $2, ... placeholders. Parameters
    /// are sent separately in text format. The server must infer their types.
    /// A connection error after sending a write can mean the write committed.
    pub fn query_one(&self, sql: &'static str, params: &[&[u8]]) -> Result<Option<Row>, Error> {
        let request = prepare(sql, params)?;
        let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), self.port);
        let timeout = Duration::from_secs(3);
        let mut stream =
            TcpStream::connect_timeout(&addr, timeout).map_err(|_| Error::Unavailable)?;
        stream
            .set_read_timeout(Some(timeout))
            .map_err(|_| Error::Unavailable)?;
        stream
            .set_write_timeout(Some(timeout))
            .map_err(|_| Error::Unavailable)?;
        let mut start = b"\0\x03\0\0user\0".to_vec();
        start.extend_from_slice(self.user.as_bytes());
        start.extend_from_slice(b"\0database\0");
        start.extend_from_slice(self.database.as_bytes());
        start.extend_from_slice(b"\0client_encoding\0UTF8\0\0");
        let mut packet = Vec::new();
        message(&mut packet, &start);
        stream.write_all(&packet).map_err(|_| Error::Unavailable)?;
        authenticate(&mut stream)?;
        stream.write_all(&request).map_err(|_| Error::Unavailable)?;
        let result = receive(&mut stream);
        let _ = stream.write_all(b"X\0\0\0\x04");
        result
    }
}

fn valid_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 63 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

// All callers bound the payload before converting the length.
fn message(packet: &mut Vec<u8>, body: &[u8]) {
    packet.extend_from_slice(&((body.len() + 4) as u32).to_be_bytes());
    packet.extend_from_slice(body);
}

fn prepare(sql: &str, params: &[&[u8]]) -> Result<Vec<u8>, Error> {
    if sql.is_empty() || sql.len() > 8192 || sql.as_bytes().contains(&0) || params.len() > 16 {
        return Err(Error::InvalidInput);
    }
    let mut parse = vec![0];
    parse.extend_from_slice(sql.as_bytes());
    parse.extend_from_slice(&[0, 0, 0]);
    let mut bind = vec![0, 0, 0, 0];
    bind.extend_from_slice(&(params.len() as u16).to_be_bytes());
    for &value in params {
        if value.len() > 8192 || value.contains(&0) || !verified::bind_text(&mut bind, value) {
            return Err(Error::InvalidInput);
        }
    }
    bind.extend_from_slice(&[0, 0]);
    let mut packet = vec![b'P'];
    message(&mut packet, &parse);
    packet.push(b'B');
    message(&mut packet, &bind);
    // Execute the unnamed portal, then Sync. No simple query interpolation.
    packet.extend_from_slice(b"E\0\0\0\x09\0\0\0\0\0S\0\0\0\x04");
    Ok(packet)
}

fn take<'a>(bytes: &mut &'a [u8], n: usize) -> Result<&'a [u8], Error> {
    if n > bytes.len() {
        return Err(Error::Protocol);
    }
    let (field, tail) = bytes.split_at(n);
    *bytes = tail;
    Ok(field)
}

fn row(mut bytes: &[u8]) -> Result<Row, Error> {
    let count = take(&mut bytes, 2)?;
    let n = u16::from_be_bytes([count[0], count[1]]);
    if n > 64 {
        return Err(Error::Protocol);
    }
    let mut columns = Vec::new();
    for _ in 0..n {
        let size = take(&mut bytes, 4)?;
        let len = u32::from_be_bytes([size[0], size[1], size[2], size[3]]);
        if len == u32::MAX {
            columns.push(None);
        } else {
            columns.push(Some(take(&mut bytes, len as usize)?.to_vec()));
        }
    }
    if !bytes.is_empty() {
        return Err(Error::Protocol);
    }
    Ok(columns)
}

fn read_message<R: Read>(stream: &mut R) -> Result<(u8, Vec<u8>), Error> {
    let mut head = [0; 5];
    stream
        .read_exact(&mut head)
        .map_err(|_| Error::Unavailable)?;
    let len = u32::from_be_bytes([head[1], head[2], head[3], head[4]]);
    let count = verified::payload_length(len, 65536).ok_or(Error::Protocol)?;
    let mut body = vec![0; count];
    stream
        .read_exact(&mut body)
        .map_err(|_| Error::Unavailable)?;
    if head[0] == b'E' {
        return Err(Error::Rejected);
    }
    Ok((head[0], body))
}

fn authenticate<R: Read>(stream: &mut R) -> Result<(), Error> {
    let (tag, body) = read_message(stream)?;
    if tag != b'R' || body.as_slice() != [0, 0, 0, 0] {
        return Err(Error::UnsupportedAuthentication);
    }
    for _ in 0..64 {
        let (tag, body) = read_message(stream)?;
        match tag {
            b'K' | b'S' | b'N' => {}
            b'Z' if body.as_slice() == b"I" => return Ok(()),
            _ => return Err(Error::Protocol),
        }
    }
    Err(Error::Protocol)
}

fn receive<R: Read>(stream: &mut R) -> Result<Option<Row>, Error> {
    let mut result = None;
    let mut phase = 0;
    for _ in 0..64 {
        let (tag, body) = read_message(stream)?;
        match tag {
            b'N' => {}
            b'1' if phase == 0 && body.is_empty() => phase = 1,
            b'2' if phase == 1 && body.is_empty() => phase = 2,
            b'D' if phase == 2 => {
                if result.is_some() {
                    return Err(Error::TooManyRows);
                }
                result = Some(row(&body)?);
            }
            b'C' if phase == 2 && body.len() > 1 && body.last() == Some(&0) => phase = 3,
            b'Z' if phase == 3 && body.as_slice() == b"I" => return Ok(result),
            _ => return Err(Error::Protocol),
        }
    }
    Err(Error::Protocol)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_settings_and_oversized_values_without_io() {
        assert!(LocalRepo::new(0, "db", "user").is_err());
        assert!(LocalRepo::new(5432, "x\0y", "user").is_err());
        assert!(LocalRepo::new(5432, "db", "").is_err());
        assert!(prepare("SELECT $1", &[b"bad\0value"]).is_err());
        assert!(prepare("SELECT $1", &[&vec![b'x'; 8193]]).is_err());
        assert!(prepare("SELECT $1", &[&vec![b'x'; 8192]]).is_ok());
    }

    #[test]
    fn binds_text_separately_from_sql() {
        let wire = prepare("SELECT $1", &[b"a'b"]).unwrap();
        assert!(wire.as_slice() == b"P\0\0\0\x11\0SELECT $1\0\0\0B\0\0\0\x13\0\0\0\0\0\x01\0\0\0\x03a'b\0\0E\0\0\0\x09\0\0\0\0\0S\0\0\0\x04");
    }

    #[test]
    fn a_null_is_distinct_from_an_empty_value() {
        let columns = row(b"\0\x02\xff\xff\xff\xff\0\0\0\0").unwrap();
        assert!(columns.len() == 2 && columns[0].is_none());
        assert!(columns[1].as_ref().unwrap().is_empty());
        assert!(row(b"\0\x01\0\0\0\x02a").is_err());
        assert!(row(b"\0\x00garbage").is_err());
        assert!(row(b"\0A").is_err());
    }

    #[test]
    fn message_length_excludes_only_the_tag() {
        assert!(verified::payload_length(3, 8).is_none());
        assert!(verified::payload_length(4, 0) == Some(0));
        assert!(verified::payload_length(12, 8) == Some(8));
        assert!(verified::payload_length(13, 8).is_none());
        assert!(verified::payload_length(u32::MAX, 65536).is_none());
    }

    #[test]
    fn refuses_challenges_incomplete_queries_and_extra_rows() {
        let mut challenge = &b"R\0\0\0\x08\0\0\0\x03"[..];
        assert!(authenticate(&mut challenge) == Err(Error::UnsupportedAuthentication));
        let mut error = &b"E\0\0\0\x04"[..];
        assert!(receive(&mut error) == Err(Error::Rejected));
        let mut early = &b"Z\0\0\0\x05I"[..];
        assert!(receive(&mut early) == Err(Error::Protocol));
        let mut extra = &b"1\0\0\0\x042\0\0\0\x04D\0\0\0\x06\0\0D\0\0\0\x06\0\0"[..];
        assert!(receive(&mut extra) == Err(Error::TooManyRows));
        let mut missing_ready = &b"1\0\0\0\x042\0\0\0\x04C\0\0\0\x0dSELECT 0\0"[..];
        assert!(receive(&mut missing_ready) == Err(Error::Unavailable));
    }
}
