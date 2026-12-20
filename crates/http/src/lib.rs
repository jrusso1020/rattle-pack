//! Bounded request framing and response encoding for an HTTP/1.1 subset.

#[cfg_attr(feature = "rust-compat", path = "rust_compat.rs")]
mod verified;

mod syntax;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ParseError {
    BadRequest,
    HeaderTooLarge,
    BodyTooLarge,
    UnsupportedFraming,
    UnsupportedExpectation,
    TruncatedHead,
    TruncatedBody,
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

/// An entire request. The method and target retain their original wire bytes.
#[derive(Debug, Eq, PartialEq)]
pub struct Request {
    pub method: Vec<u8>,
    pub target: Vec<u8>,
    pub body: Vec<u8>,
    pub close: bool,
}

/// Incrementally parse one request at a time on a single connection.
pub struct RequestParser {
    max_head: usize,
    max_body: usize,
    head: Vec<u8>,
    request: Option<Request>,
    remaining: usize,
    failure: Option<ParseError>,
}

impl RequestParser {
    /// `max_head` counts bytes through the terminating CRLF pair.
    pub fn new(max_head: usize, max_body: usize) -> Self {
        Self {
            max_head,
            max_body,
            head: Vec::new(),
            request: None,
            remaining: 0,
            failure: None,
        }
    }

    /// Consume up to one request and return the number of bytes consumed.
    ///
    /// If input includes a later request, feed the unconsumed suffix again.
    /// If an error is returned, close the connection. The parser stays failed.
    pub fn push(&mut self, input: &[u8]) -> Result<(usize, Option<Request>), ParseError> {
        if let Some(error) = self.failure {
            return Err(error);
        }
        let result = self.push_inner(input);
        if let Err(error) = result {
            self.failure = Some(error);
            return Err(error);
        }
        result
    }

    fn push_inner(&mut self, input: &[u8]) -> Result<(usize, Option<Request>), ParseError> {
        let mut consumed = 0;
        while self.request.is_none() && consumed < input.len() {
            if self.head.len() == self.max_head {
                return Err(ParseError::HeaderTooLarge);
            }
            self.head.push(input[consumed]);
            consumed += 1;
            if self.head.as_slice().ends_with(b"\r\n\r\n") {
                let (request, size) = syntax::parse_head(self.head.as_slice(), self.max_body)?;
                self.head.clear();
                if size == 0 {
                    return Ok((consumed, Some(request)));
                }
                self.request = Some(request);
                self.remaining = size;
            } else if self.head.len() == self.max_head {
                return Err(ParseError::HeaderTooLarge);
            }
        }

        if let Some(request) = &mut self.request {
            let used =
                verified::append_body(&mut request.body, &input[consumed..], &mut self.remaining);
            consumed += used;
            if self.remaining == 0 {
                return Ok((consumed, self.request.take()));
            }
        }
        Ok((consumed, None))
    }

    /// Check whether EOF is at a request boundary.
    pub fn finish(&self) -> Result<(), ParseError> {
        if let Some(error) = self.failure {
            return Err(error);
        }
        if self.request.is_some() {
            return Err(ParseError::TruncatedBody);
        }
        if !self.head.is_empty() {
            return Err(ParseError::TruncatedHead);
        }
        Ok(())
    }
}

/// The fixed set of response codes emitted by this encoder.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Ok,
    Created,
    BadRequest,
    NotFound,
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
    let mut response = Vec::new();
    response.extend_from_slice(b"HTTP/1.1 ");
    response.extend_from_slice(status.wire_status());
    response.extend_from_slice(b"\r\nContent-Length: ");
    response.extend_from_slice(body.len().to_string().as_bytes());
    response.extend_from_slice(b"\r\nContent-Type: application/octet-stream");
    response.extend_from_slice(b"\r\nX-Content-Type-Options: nosniff");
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
