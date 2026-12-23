//! Bounded request framing and response encoding for an HTTP/1.1 subset.

#[cfg_attr(feature = "rust-compat", path = "rust_compat.rs")]
mod verified;

#[cfg_attr(feature = "rust-compat", path = "syntax_compat.rs")]
mod syntax;

#[cfg_attr(feature = "rust-compat", path = "grammar_atoms_compat.rs")]
mod grammar_atoms;

pub use verified::{ParseError, Request, RequestParser};

/// Owned field names and OWS-trimmed values, preserving wire order.
pub type HeaderFields = Vec<(Vec<u8>, Vec<u8>)>;

impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Request(..)")
    }
}

impl Request {
    /// All matching trimmed values in original wire order. No comma joining.
    pub fn header_values(&self, name: &[u8]) -> Vec<&[u8]> {
        let mut values = Vec::new();
        for (field, value) in &self.headers {
            if field.eq_ignore_ascii_case(name) {
                values.push(value.as_slice());
            }
        }
        values
    }
}

impl ParseError {
    /// Map parser failures to self-delimited error responses. Close afterward.
    pub fn status(&self) -> Status {
        match self {
            Self::HeaderTooLarge => Status::RequestHeaderFieldsTooLarge,
            Self::BodyTooLarge => Status::PayloadTooLarge,
            Self::UnsupportedExpectation => Status::ExpectationFailed,
            _ => Status::BadRequest,
        }
    }
}

/// The fixed set of response codes emitted by this encoder.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Ok,
    Created,
    BadRequest,
    Unauthorized,
    Forbidden,
    NotFound,
    MethodNotAllowed,
    Conflict,
    PayloadTooLarge,
    UnsupportedMediaType,
    UnprocessableContent,
    ExpectationFailed,
    RequestHeaderFieldsTooLarge,
    InternalServerError,
    ServiceUnavailable,
}

impl Status {
    fn wire_status(self) -> &'static [u8] {
        match self {
            Self::Ok => b"200 OK",
            Self::Created => b"201 Created",
            Self::BadRequest => b"400 Bad Request",
            Self::Unauthorized => b"401 Unauthorized",
            Self::Forbidden => b"403 Forbidden",
            Self::NotFound => b"404 Not Found",
            Self::MethodNotAllowed => b"405 Method Not Allowed",
            Self::Conflict => b"409 Conflict",
            Self::UnsupportedMediaType => b"415 Unsupported Media Type",
            Self::UnprocessableContent => b"422 Unprocessable Content",
            Self::PayloadTooLarge => b"413 Content Too Large",
            Self::ExpectationFailed => b"417 Expectation Failed",
            Self::RequestHeaderFieldsTooLarge => b"431 Request Header Fields Too Large",
            Self::ServiceUnavailable => b"503 Service Unavailable",
            Self::InternalServerError => b"500 Internal Server Error",
        }
    }
}

/// Encode an HTTP/1.1 response with an exact Content-Length and fixed fields.
///
/// Set `head_only` for HEAD to advertise the representation length and omit
/// its bytes. Set `close` when the connection will end after this response.
pub fn encode_response(status: Status, body: &[u8], close: bool, head_only: bool) -> Vec<u8> {
    encode_with_content_type(
        status,
        body,
        close,
        head_only,
        b"application/octet-stream",
        &[],
        &[],
    )
}

/// Encode a fixed-length HTTP/1.1 response containing JSON representation bytes.
pub fn encode_json_response(status: Status, body: &[u8], close: bool, head_only: bool) -> Vec<u8> {
    encode_with_content_type(
        status,
        body,
        close,
        head_only,
        b"application/json",
        &[],
        &[],
    )
}

/// Fixed representation types supported by the wire encoder.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContentType {
    Binary,
    Text,
    Json,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResponseFieldError {
    InvalidAllow,
    InvalidHeader,
    ReservedHeader,
    HeaderLimit,
}

/// Encode fixed typed fields. Allow methods use the server's uppercase-letter subset.
/// A 405 requires at least one method; no arbitrary response headers are accepted.
pub fn encode_response_fields(
    status: Status,
    body: &[u8],
    close: bool,
    head_only: bool,
    content_type: ContentType,
    allow: &[Vec<u8>],
) -> Result<Vec<u8>, ResponseFieldError> {
    encode_response_headers(status, body, close, head_only, content_type, allow, &[])
}

/// Application fields are limited to 32 entries and 4096 serialized bytes.
/// Framing, hop-by-hop and encoder-owned fields cannot be overridden.
pub fn validate_response_headers(headers: &[(Vec<u8>, Vec<u8>)]) -> Result<(), ResponseFieldError> {
    if headers.len() > 32 {
        return Err(ResponseFieldError::HeaderLimit);
    }
    let mut bytes = 0usize;
    for (name, value) in headers {
        if !grammar_atoms::is_token(name)
            || !value.iter().all(|b| *b == b'\t' || (32..=126).contains(b))
        {
            return Err(ResponseFieldError::InvalidHeader);
        }
        for reserved in [
            b"content-length".as_slice(),
            b"transfer-encoding",
            b"connection",
            b"keep-alive",
            b"proxy-connection",
            b"te",
            b"trailer",
            b"upgrade",
            b"content-type",
            b"allow",
            b"x-content-type-options",
            b"host",
            b"proxy-authenticate",
            b"proxy-authorization",
        ] {
            if name.eq_ignore_ascii_case(reserved) {
                return Err(ResponseFieldError::ReservedHeader);
            }
        }
        bytes = bytes
            .checked_add(name.len())
            .and_then(|n| n.checked_add(value.len()))
            .and_then(|n| n.checked_add(4))
            .ok_or(ResponseFieldError::HeaderLimit)?;
        if bytes > 4096 {
            return Err(ResponseFieldError::HeaderLimit);
        }
    }
    Ok(())
}

pub fn encode_response_headers(
    status: Status,
    body: &[u8],
    close: bool,
    head_only: bool,
    content_type: ContentType,
    allow: &[Vec<u8>],
    headers: &[(Vec<u8>, Vec<u8>)],
) -> Result<Vec<u8>, ResponseFieldError> {
    validate_response_headers(headers)?;
    if (status == Status::MethodNotAllowed && allow.is_empty())
        || allow
            .iter()
            .any(|m| m.is_empty() || !m.iter().all(|b| b.is_ascii_uppercase()))
    {
        return Err(ResponseFieldError::InvalidAllow);
    }
    let kind: &[u8] = match content_type {
        ContentType::Binary => b"application/octet-stream",
        ContentType::Text => b"text/plain; charset=utf-8",
        ContentType::Json => b"application/json",
    };
    Ok(encode_with_content_type(
        status, body, close, head_only, kind, allow, headers,
    ))
}

fn encode_with_content_type(
    status: Status,
    body: &[u8],
    close: bool,
    head_only: bool,
    content_type: &[u8],
    allow: &[Vec<u8>],
    headers: &[(Vec<u8>, Vec<u8>)],
) -> Vec<u8> {
    let mut response = Vec::new();
    response.extend_from_slice(b"HTTP/1.1 ");
    response.extend_from_slice(status.wire_status());
    response.extend_from_slice(b"\r\nContent-Length: ");
    response.extend_from_slice(body.len().to_string().as_bytes());
    response.extend_from_slice(b"\r\nContent-Type: ");
    response.extend_from_slice(content_type);
    response.extend_from_slice(b"\r\nX-Content-Type-Options: nosniff");
    if !allow.is_empty() {
        response.extend_from_slice(b"\r\nAllow: ");
        for (index, method) in allow.iter().enumerate() {
            if index != 0 {
                response.extend_from_slice(b", ");
            }
            response.extend_from_slice(method);
        }
    }
    for (name, value) in headers {
        response.extend_from_slice(b"\r\n");
        response.extend_from_slice(name);
        response.extend_from_slice(b": ");
        response.extend_from_slice(value);
    }
    if close {
        response.extend_from_slice(b"\r\nConnection: close");
    }
    response.extend_from_slice(b"\r\n\r\n");
    if !head_only {
        response.extend_from_slice(body);
    }
    response
}

#[cfg(test)]
mod tests;

mod outbound;
pub use outbound::{encode_request_head, valid_authority, RequestEncodeError};
mod response;
pub use response::{Response, ResponseError, ResponseLimits, ResponseParser};
