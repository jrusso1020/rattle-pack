//! Buffered multipart/form-data subset. See the upload example for application policy.
use pack_http::{Request, Status};

#[derive(Clone, Copy)]
pub struct Limits {
    pub max_body: usize,
    pub max_parts: usize,
    /// Per part, excluding the final CRLF CRLF.
    pub max_headers: usize,
    /// Per part, excluding framing.
    pub max_data: usize,
}

/// All metadata is untrusted. Never use a client filename as a path.
pub struct Part<'a> {
    pub name: &'a str,
    pub filename: Option<&'a str>,
    pub data: &'a [u8],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    UnsupportedMedia,
    Malformed,
    TooLarge,
}

impl Error {
    pub fn status(self) -> Status {
        match self {
            Self::UnsupportedMedia => Status::UnsupportedMediaType,
            Self::Malformed => Status::BadRequest,
            Self::TooLarge => Status::PayloadTooLarge,
        }
    }
}

use self::Error::{Malformed, TooLarge, UnsupportedMedia};

fn parameter<'a>(raw: &'a str, key: &str) -> Result<&'a str, Error> {
    let mut pair = raw.trim().splitn(2, '=');
    if !pair.next().unwrap_or("").eq_ignore_ascii_case(key) {
        return Err(Malformed);
    }
    pair.next().ok_or(Malformed)
}

fn token(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

fn boundary(request: &Request) -> Result<&[u8], Error> {
    let types = request.header_values(b"content-type");
    if types.len() != 1 || !request.header_values(b"content-encoding").is_empty() {
        return Err(UnsupportedMedia);
    }
    let media = std::str::from_utf8(types[0]).map_err(|_| UnsupportedMedia)?;
    let mut fields = media.split(';');
    if !fields
        .next()
        .unwrap_or("")
        .trim()
        .eq_ignore_ascii_case("multipart/form-data")
    {
        return Err(UnsupportedMedia);
    }
    let raw = parameter(fields.next().ok_or(Malformed)?, "boundary")?;
    let value = if raw.starts_with('"') && raw.ends_with('"') && raw.len() >= 2 {
        &raw[1..raw.len() - 1]
    } else {
        raw
    };
    if fields.next().is_some() || value.len() > 70 || !token(value) {
        return Err(Malformed);
    }
    Ok(value.as_bytes())
}

fn quoted<'a>(raw: &'a str, key: &str) -> Result<&'a str, Error> {
    let value = parameter(raw, key)?;
    if value.len() < 2 || !value.starts_with('"') || !value.ends_with('"') {
        return Err(Malformed);
    }
    let inner = &value[1..value.len() - 1];
    if !token(inner) || inner == "." || inner == ".." {
        return Err(Malformed);
    }
    Ok(inner)
}

fn metadata(raw: &[u8]) -> Result<(&str, Option<&str>), Error> {
    let text = std::str::from_utf8(raw).map_err(|_| Malformed)?;
    let mut disposition = None;
    let mut typed = false;
    for line in text.split("\r\n") {
        if !line.bytes().all(|b| (32..=126).contains(&b)) {
            return Err(Malformed);
        }
        let mut pair = line.splitn(2, ':');
        let key = pair.next().ok_or(Malformed)?;
        let value = pair.next().ok_or(Malformed)?.trim();
        if key.eq_ignore_ascii_case("content-disposition") && disposition.is_none() {
            disposition = Some(value);
        } else if key.eq_ignore_ascii_case("content-type") && !typed {
            let mut media = value.split('/');
            if !token(media.next().unwrap_or(""))
                || !token(media.next().unwrap_or(""))
                || media.next().is_some()
            {
                return Err(Malformed);
            }
            typed = true;
        } else {
            return Err(Malformed);
        }
    }
    let mut fields = disposition.ok_or(Malformed)?.split(';');
    if !fields
        .next()
        .unwrap_or("")
        .trim()
        .eq_ignore_ascii_case("form-data")
    {
        return Err(Malformed);
    }
    let name = quoted(fields.next().ok_or(Malformed)?, "name")?;
    let filename = match fields.next() {
        Some(field) => Some(quoted(field, "filename")?),
        None => None,
    };
    if fields.next().is_some() {
        return Err(Malformed);
    }
    Ok((name, filename))
}

// Only a complete delimiter line ends binary data. Boundary length is capped at 70.
fn find_end(data: &[u8], marker: &[u8], limit: usize) -> Result<usize, Error> {
    for i in 0..data.len() {
        if i > limit {
            return Err(TooLarge);
        }
        if data[i..].starts_with(marker) {
            let rest = &data[i + marker.len()..];
            if rest.starts_with(b"--\r\n") && rest.len() > 4 {
                return Err(Malformed);
            }
            if rest.starts_with(b"\r\n") || rest == b"--" || rest == b"--\r\n" {
                return Ok(i);
            }
        }
    }
    Err(Malformed)
}

/// Parse all parts or fail without returning any. The wire body cap still applies
/// before dispatch. No file I/O, charset conversion or nested multipart decoding.
pub fn parse(request: &Request, limits: Limits) -> Result<Vec<Part<'_>>, Error> {
    let boundary = boundary(request)?;
    if request.body.len() > limits.max_body {
        return Err(TooLarge);
    }
    let mut marker = b"\r\n--".to_vec();
    marker.extend_from_slice(boundary);
    if !request.body.starts_with(&marker[2..]) {
        return Err(Malformed);
    }
    let mut rest = &request.body[marker.len() - 2..];
    let mut parts = Vec::new();
    loop {
        if !rest.starts_with(b"\r\n") {
            return Err(Malformed);
        }
        if parts.len() == limits.max_parts {
            return Err(TooLarge);
        }
        rest = &rest[2..];
        let mut size = 0;
        while !rest[size..].starts_with(b"\r\n\r\n") {
            if size == rest.len() {
                return Err(Malformed);
            }
            if size == limits.max_headers {
                return Err(TooLarge);
            }
            size += 1;
        }
        let (name, filename) = metadata(&rest[..size])?;
        let data = &rest[size + 4..];
        let end = find_end(data, &marker, limits.max_data)?;
        parts.push(Part {
            name,
            filename,
            data: &data[..end],
        });
        rest = &data[end + marker.len()..];
        if rest == b"--" || rest == b"--\r\n" {
            return Ok(parts);
        }
    }
}
