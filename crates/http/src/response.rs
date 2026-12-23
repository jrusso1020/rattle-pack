//! Bounded response framing. Shared verified head scan/field atoms; no new theorem.
use super::{
    grammar_atoms::decimal_length,
    syntax, validate_response_headers,
    verified::{append_body, take_head, HeadStop},
    HeaderFields,
};
#[derive(Clone, Copy, Debug)]
pub struct ResponseLimits {
    pub max_head: usize,
    pub max_body: usize,
    pub max_framing: usize,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResponseError {
    InvalidLimits,
    HeadTooLarge,
    BodyTooLarge,
    FramingTooLarge,
    BadResponse,
    UnsupportedFraming,
    UnsupportedEncoding,
    UnexpectedEof,
    AlreadyComplete,
}
#[derive(Eq, PartialEq)]
pub struct Response {
    pub status: u16,
    pub headers: HeaderFields,
    pub trailers: HeaderFields,
    pub body: Vec<u8>,
}
impl std::fmt::Debug for Response {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Response(..)")
    }
}
impl Response {
    pub fn header_values(&self, name: &[u8]) -> Vec<&[u8]> {
        let mut values = Vec::new();
        for (field, value) in &self.headers {
            if field.eq_ignore_ascii_case(name) {
                values.push(value.as_slice());
            }
        }
        values
    }
    pub fn text(&self) -> Result<&str, std::str::Utf8Error> {
        std::str::from_utf8(&self.body)
    }
}
#[derive(Clone, Copy, Eq, PartialEq)]
enum Mode {
    Head,
    Fixed,
    Eof,
    Size,
    Data,
    Cr,
    Lf,
    Trailer,
}
pub struct ResponseParser {
    limits: ResponseLimits,
    head_only: bool,
    head: Vec<u8>,
    line: Vec<u8>,
    response: Option<Response>,
    mode: Mode,
    remaining: usize,
    framing: usize,
    failure: Option<ResponseError>,
    done: bool,
}
impl ResponseParser {
    pub fn new(limits: ResponseLimits, head_only: bool) -> Self {
        Self {
            limits,
            head_only,
            head: Vec::new(),
            line: Vec::new(),
            response: None,
            mode: Mode::Head,
            remaining: 0,
            framing: 0,
            failure: if limits.max_head == 0 || limits.max_framing == 0 {
                Some(ResponseError::InvalidLimits)
            } else {
                None
            },
            done: false,
        }
    }
    /// Consume at most one response; return the untouched suffix count to the caller.
    /// Errors are sticky. A delivered parser cannot be reused.
    pub fn push(&mut self, input: &[u8]) -> Result<(usize, Option<Response>), ResponseError> {
        if let Some(error) = self.failure {
            return Err(error);
        }
        if self.done {
            return Err(ResponseError::AlreadyComplete);
        }
        let result = self.advance(input);
        if let Err(error) = result {
            self.failure = Some(error);
        }
        result
    }
    fn deliver(&mut self, used: usize) -> (usize, Option<Response>) {
        self.done = true;
        (used, self.response.take())
    }
    fn advance(&mut self, input: &[u8]) -> Result<(usize, Option<Response>), ResponseError> {
        let mut used = 0;
        if self.mode == Mode::Head {
            let (rest, stop) = take_head(&mut self.head, input, self.limits.max_head);
            used = input.len() - rest.len();
            match stop {
                HeadStop::Waiting => return Ok((used, None)),
                HeadStop::Full => return Err(ResponseError::HeadTooLarge),
                HeadStop::Ready => {}
            }
            let (response, mode, size) =
                parse_head(&self.head, self.head_only, self.limits.max_body)?;
            self.response = Some(response);
            self.mode = mode;
            self.remaining = size;
            self.head.clear();
            if self.mode == Mode::Fixed && self.remaining == 0 {
                return Ok(self.deliver(used));
            }
        }
        while used < input.len() {
            let byte = input[used];
            match self.mode {
                Mode::Fixed | Mode::Data | Mode::Eof => {
                    let response = self.response.as_mut().ok_or(ResponseError::BadResponse)?;
                    let budget = self
                        .limits
                        .max_body
                        .checked_sub(response.body.len())
                        .ok_or(ResponseError::BodyTooLarge)?;
                    let mut due = if self.mode == Mode::Eof {
                        budget
                    } else {
                        self.remaining
                    };
                    if due == 0 || due > budget {
                        return Err(ResponseError::BodyTooLarge);
                    }
                    used += append_body(&mut response.body, &input[used..], &mut due);
                    if self.mode != Mode::Eof {
                        self.remaining = due;
                        if self.remaining == 0 {
                            if self.mode == Mode::Fixed {
                                return Ok(self.deliver(used));
                            }
                            self.mode = Mode::Cr;
                        }
                    }
                }
                Mode::Cr | Mode::Lf => {
                    self.metadata()?;
                    let expected = if self.mode == Mode::Cr { b'\r' } else { b'\n' };
                    if byte != expected {
                        return Err(ResponseError::BadResponse);
                    }
                    self.mode = if self.mode == Mode::Cr {
                        Mode::Lf
                    } else {
                        Mode::Size
                    };
                    used += 1;
                }
                Mode::Size | Mode::Trailer => {
                    self.metadata()?;
                    self.line.push(byte);
                    used += 1;
                    if byte != b'\n' {
                        continue;
                    }
                    let n = self.line.len();
                    if n < 2 || self.line[n - 2] != b'\r' {
                        return Err(ResponseError::BadResponse);
                    }
                    if self.mode == Mode::Size {
                        let raw = &self.line[..n - 2];
                        if raw.contains(&b';') {
                            return Err(ResponseError::UnsupportedFraming);
                        }
                        if raw.is_empty() {
                            return Err(ResponseError::BadResponse);
                        }
                        let mut size = 0usize;
                        for byte in raw {
                            let digit = match byte {
                                b'0'..=b'9' => byte - b'0',
                                b'a'..=b'f' => byte - b'a' + 10,
                                b'A'..=b'F' => byte - b'A' + 10,
                                _ => return Err(ResponseError::BadResponse),
                            };
                            size = size
                                .checked_mul(16)
                                .and_then(|v| v.checked_add(usize::from(digit)))
                                .ok_or(ResponseError::BodyTooLarge)?;
                        }
                        let body = self
                            .response
                            .as_ref()
                            .ok_or(ResponseError::BadResponse)?
                            .body
                            .len();
                        if size > self.limits.max_body - body {
                            return Err(ResponseError::BodyTooLarge);
                        }
                        self.remaining = size;
                        self.mode = if size == 0 { Mode::Trailer } else { Mode::Data };
                    } else if n == 2 {
                        return Ok(self.deliver(used));
                    } else {
                        let (name, value) = syntax::field(&self.line[..n - 2])
                            .map_err(|_| ResponseError::BadResponse)?;
                        if name.eq_ignore_ascii_case(b"content-encoding") {
                            return Err(ResponseError::UnsupportedFraming);
                        }
                        let response = self.response.as_mut().ok_or(ResponseError::BadResponse)?;
                        response.trailers.push((name.to_vec(), value.to_vec()));
                        validate_response_headers(&response.trailers)
                            .map_err(|_| ResponseError::UnsupportedFraming)?;
                    }
                    self.line.clear();
                }
                Mode::Head => return Err(ResponseError::BadResponse),
            }
        }
        Ok((used, None))
    }
    fn metadata(&mut self) -> Result<(), ResponseError> {
        if self.framing == self.limits.max_framing {
            return Err(ResponseError::FramingTooLarge);
        }
        self.framing += 1;
        Ok(())
    }
    /// EOF completes only a close-delimited body; all other incomplete states fail.
    pub fn finish(mut self) -> Result<Response, ResponseError> {
        if let Some(error) = self.failure {
            return Err(error);
        }
        if self.done {
            return Err(ResponseError::AlreadyComplete);
        }
        if self.mode != Mode::Eof {
            return Err(ResponseError::UnexpectedEof);
        }
        self.response.take().ok_or(ResponseError::UnexpectedEof)
    }
}
fn parse_head(
    head: &[u8],
    head_only: bool,
    max_body: usize,
) -> Result<(Response, Mode, usize), ResponseError> {
    let (line, mut fields) = syntax::take_line(head).map_err(|_| ResponseError::BadResponse)?;
    if line.len() < 13
        || (&line[..9] != b"HTTP/1.1 " && &line[..9] != b"HTTP/1.0 ")
        || line[12] != b' '
        || !line[9..12].iter().all(|b| b.is_ascii_digit())
        || !syntax::valid_field_value(&line[13..])
    {
        return Err(ResponseError::BadResponse);
    }
    let status = u16::from(line[9] - b'0') * 100
        + u16::from(line[10] - b'0') * 10
        + u16::from(line[11] - b'0');
    if !(100..=599).contains(&status) {
        return Err(ResponseError::BadResponse);
    }
    if status == 101 {
        return Err(ResponseError::UnsupportedFraming);
    }
    let mut response = Response {
        status,
        headers: Vec::new(),
        trailers: Vec::new(),
        body: Vec::new(),
    };
    let mut length = None;
    let mut chunked = false;
    let mut coding = None;
    loop {
        let (line, rest) = syntax::take_line(fields).map_err(|_| ResponseError::BadResponse)?;
        fields = rest;
        if line.is_empty() {
            break;
        }
        let (name, value) = syntax::field(line).map_err(|_| ResponseError::BadResponse)?;
        if name.eq_ignore_ascii_case(b"content-length") {
            if length.is_some() {
                return Err(ResponseError::UnsupportedFraming);
            }
            length = Some(value);
        } else if name.eq_ignore_ascii_case(b"transfer-encoding") {
            if chunked || !value.eq_ignore_ascii_case(b"chunked") || &head[..8] == b"HTTP/1.0" {
                return Err(ResponseError::UnsupportedFraming);
            }
            chunked = true;
        } else if name.eq_ignore_ascii_case(b"content-encoding") {
            if coding.is_some() {
                return Err(ResponseError::UnsupportedEncoding);
            }
            coding = Some(value);
        } else if name.eq_ignore_ascii_case(b"connection") {
            syntax::connection_closes(value, false).map_err(|_| ResponseError::BadResponse)?;
        } else if name.eq_ignore_ascii_case(b"upgrade") {
            return Err(ResponseError::UnsupportedFraming);
        }
        response.headers.push((name.to_vec(), value.to_vec()));
    }
    if chunked && length.is_some() {
        return Err(ResponseError::UnsupportedFraming);
    }
    let no_body = head_only || status < 200 || status == 204 || status == 304;
    if (status < 200 || status == 204) && (length.is_some() || chunked) {
        return Err(ResponseError::UnsupportedFraming);
    }
    let size = match length {
        Some(value) => {
            decimal_length(value, if no_body { usize::MAX } else { max_body }).map_err(|error| {
                if error == super::ParseError::BodyTooLarge {
                    ResponseError::BodyTooLarge
                } else {
                    ResponseError::BadResponse
                }
            })?
        }
        None => 0,
    };
    if no_body {
        return Ok((response, Mode::Fixed, 0));
    }
    if coding.is_some_and(|v| !v.eq_ignore_ascii_case(b"identity")) {
        return Err(ResponseError::UnsupportedEncoding);
    }
    if chunked {
        Ok((response, Mode::Size, 0))
    } else if length.is_some() {
        Ok((response, Mode::Fixed, size))
    } else {
        Ok((response, Mode::Eof, 0))
    }
}
