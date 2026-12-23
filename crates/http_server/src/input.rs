//! Explicit bounded application input views; independent of routing.
use super::request_query;
use pack_http::{Request, Status};

#[derive(Clone, Copy, Debug)]
pub struct QueryLimits {
    pub max_raw: usize,
    pub max_fields: usize,
    pub max_decoded: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QueryError {
    Limit,
    InvalidEscape,
    InvalidUtf8,
}

/// A missing equals differs from an explicitly empty value. Empty segments survive.
#[derive(Debug, Eq, PartialEq)]
pub struct RawQueryField<'a> {
    pub name: &'a [u8],
    pub value: Option<&'a [u8]>,
}
#[derive(Debug, Eq, PartialEq)]
pub struct QueryField {
    pub name: String,
    pub value: Option<String>,
}

/// No query and an empty query both produce zero fields; request_query preserves
/// the distinction. Raw bytes are not normalized or UTF-8 checked.
pub fn raw_query(
    request: &Request,
    limits: QueryLimits,
) -> Result<Vec<RawQueryField<'_>>, QueryError> {
    let raw = request_query(request).unwrap_or(b"");
    if raw.len() > limits.max_raw {
        return Err(QueryError::Limit);
    }
    let mut fields = Vec::new();
    if raw.is_empty() {
        return Ok(fields);
    }
    for field in raw.split(|b| *b == b'&') {
        if fields.len() == limits.max_fields {
            return Err(QueryError::Limit);
        }
        let mut parts = field.splitn(2, |b| *b == b'=');
        fields.push(RawQueryField {
            name: parts.next().unwrap_or(b""),
            value: parts.next(),
        });
    }
    Ok(fields)
}

fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
fn decode(mut raw: &[u8], remaining: &mut usize) -> Result<String, QueryError> {
    let mut bytes = Vec::new();
    while let Some((&byte, rest)) = raw.split_first() {
        let decoded;
        if byte == b'%' {
            if rest.len() < 2 {
                return Err(QueryError::InvalidEscape);
            }
            decoded = hex(rest[0]).ok_or(QueryError::InvalidEscape)? * 16
                + hex(rest[1]).ok_or(QueryError::InvalidEscape)?;
            raw = &rest[2..];
        } else {
            decoded = if byte == b'+' { b' ' } else { byte };
            raw = rest;
        }
        if *remaining == 0 {
            return Err(QueryError::Limit);
        }
        *remaining -= 1;
        bytes.push(decoded);
    }
    String::from_utf8(bytes).map_err(|_| QueryError::InvalidUtf8)
}

/// Form-style decoding exactly once: plus is space, percent escapes yield bytes,
/// then strict UTF-8. Duplicates and wire order survive; no bracket/nesting syntax.
pub fn decoded_query(
    request: &Request,
    limits: QueryLimits,
) -> Result<Vec<QueryField>, QueryError> {
    let raw = raw_query(request, limits)?;
    let mut remaining = limits.max_decoded;
    let mut fields = Vec::new();
    for field in raw {
        let name = decode(field.name, &mut remaining)?;
        let value = match field.value {
            Some(value) => Some(decode(value, &mut remaining)?),
            None => None,
        };
        fields.push(QueryField { name, value });
    }
    Ok(fields)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum JsonBodyError {
    UnsupportedMediaType,
    TooLarge,
    InvalidJson,
    InvalidInput,
}
impl JsonBodyError {
    pub fn status(self) -> Status {
        match self {
            Self::UnsupportedMediaType => Status::UnsupportedMediaType,
            Self::TooLarge => Status::PayloadTooLarge,
            Self::InvalidJson => Status::BadRequest,
            Self::InvalidInput => Status::UnprocessableContent,
        }
    }
}

/// Validate media type/encoding, then cap, then invoke the application's typed
/// decoder once. Reuse an existing decoder; this helper does not implement JSON.
pub fn decode_json_body<T>(
    request: &Request,
    max_body: usize,
    decode: fn(&[u8]) -> Result<T, JsonBodyError>,
) -> Result<T, JsonBodyError> {
    let types = request.header_values(b"content-type");
    if types.len() != 1 || !request.header_values(b"content-encoding").is_empty() {
        return Err(JsonBodyError::UnsupportedMediaType);
    }
    let media = std::str::from_utf8(types[0]).map_err(|_| JsonBodyError::UnsupportedMediaType)?;
    let mut parts = media.split(';');
    if !parts
        .next()
        .unwrap_or("")
        .trim()
        .eq_ignore_ascii_case("application/json")
    {
        return Err(JsonBodyError::UnsupportedMediaType);
    }
    if let Some(parameter) = parts.next() {
        let mut pair = parameter.splitn(2, '=');
        let name = pair.next().unwrap_or("").trim();
        let value = pair.next().unwrap_or("").trim();
        if !name.eq_ignore_ascii_case("charset")
            || !(value.eq_ignore_ascii_case("utf-8") || value.eq_ignore_ascii_case("\"utf-8\""))
        {
            return Err(JsonBodyError::UnsupportedMediaType);
        }
    }
    if parts.next().is_some() {
        return Err(JsonBodyError::UnsupportedMediaType);
    }
    if request.body.len() > max_body {
        return Err(JsonBodyError::TooLarge);
    }
    decode(&request.body)
}
