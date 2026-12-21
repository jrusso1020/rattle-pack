//! Bounded request framing and response encoding for an HTTP/1.1 subset.

#[cfg_attr(feature = "rust-compat", path = "rust_compat.rs")]
mod verified;

#[cfg_attr(feature = "rust-compat", path = "syntax_compat.rs")]
mod syntax;

#[cfg_attr(feature = "rust-compat", path = "grammar_atoms_compat.rs")]
mod grammar_atoms;

pub use verified::{ParseError, Request, RequestParser};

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
    NotFound,
    MethodNotAllowed,
    Conflict,
    PayloadTooLarge,
    ExpectationFailed,
    RequestHeaderFieldsTooLarge,
    InternalServerError,
}

impl Status {
    fn wire_status(self) -> &'static [u8] {
        match self {
            Self::Ok => b"200 OK",
            Self::Created => b"201 Created",
            Self::BadRequest => b"400 Bad Request",
            Self::NotFound => b"404 Not Found",
            Self::MethodNotAllowed => b"405 Method Not Allowed",
            Self::Conflict => b"409 Conflict",
            Self::PayloadTooLarge => b"413 Content Too Large",
            Self::ExpectationFailed => b"417 Expectation Failed",
            Self::RequestHeaderFieldsTooLarge => b"431 Request Header Fields Too Large",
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
    )
}

/// Encode a fixed-length HTTP/1.1 response containing JSON representation bytes.
pub fn encode_json_response(status: Status, body: &[u8], close: bool, head_only: bool) -> Vec<u8> {
    encode_with_content_type(status, body, close, head_only, b"application/json", &[])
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
        status, body, close, head_only, kind, allow,
    ))
}

fn encode_with_content_type(
    status: Status,
    body: &[u8],
    close: bool,
    head_only: bool,
    content_type: &[u8],
    allow: &[Vec<u8>],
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
