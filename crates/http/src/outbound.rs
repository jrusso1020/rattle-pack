//! Outbound serialization shares the origin-request grammar and validated fields.
use super::{grammar_atoms, validate_response_headers, ContentType, Request, ResponseFieldError};
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RequestEncodeError {
    InvalidLine,
    InvalidAuthority,
    HeaderTooLarge,
    Fields(ResponseFieldError),
}
pub fn valid_authority(value: &[u8]) -> bool {
    grammar_atoms::valid_host(value)
}
/// One origin-form HTTP/1.1 request, always Connection: close and identity coding.
/// Only the head is allocated here; callers write the representation separately.
pub fn encode_request_head(
    request: &Request,
    authority: &[u8],
    kind: ContentType,
    max_head: usize,
) -> Result<Vec<u8>, RequestEncodeError> {
    let length = request
        .method
        .len()
        .checked_add(request.target.len())
        .and_then(|n| n.checked_add(authority.len()))
        .and_then(|n| n.checked_add(12))
        .ok_or(RequestEncodeError::HeaderTooLarge)?;
    if length > max_head {
        return Err(RequestEncodeError::HeaderTooLarge);
    }
    if !valid_authority(authority) {
        return Err(RequestEncodeError::InvalidAuthority);
    }
    validate_response_headers(&request.headers).map_err(RequestEncodeError::Fields)?;
    for (name, _) in &request.headers {
        if name.eq_ignore_ascii_case(b"expect") || name.eq_ignore_ascii_case(b"accept-encoding") {
            return Err(RequestEncodeError::Fields(
                ResponseFieldError::ReservedHeader,
            ));
        }
    }
    let mut head = Vec::new();
    head.extend_from_slice(&request.method);
    head.push(b' ');
    head.extend_from_slice(&request.target);
    head.extend_from_slice(b" HTTP/1.1");
    grammar_atoms::request_line(&head).map_err(|_| RequestEncodeError::InvalidLine)?;
    head.extend_from_slice(b"\r\nHost: ");
    head.extend_from_slice(authority);
    head.extend_from_slice(b"\r\nContent-Length: ");
    head.extend_from_slice(request.body.len().to_string().as_bytes());
    head.extend_from_slice(b"\r\nContent-Type: ");
    head.extend_from_slice(match kind {
        ContentType::Binary => b"application/octet-stream",
        ContentType::Text => b"text/plain; charset=utf-8",
        ContentType::Json => b"application/json",
    });
    head.extend_from_slice(b"\r\nConnection: close\r\nAccept-Encoding: identity");
    for (name, value) in &request.headers {
        head.extend_from_slice(b"\r\n");
        head.extend_from_slice(name);
        head.extend_from_slice(b": ");
        head.extend_from_slice(value);
    }
    head.extend_from_slice(b"\r\n\r\n");
    if head.len() > max_head {
        return Err(RequestEncodeError::HeaderTooLarge);
    }
    Ok(head)
}
