//! Handlers and bounded sequential loopback serving over pack_http.
pub mod auth;

use pack_http::{
    encode_response, encode_response_headers, validate_response_headers, ContentType, ParseError,
    Request, RequestParser, ResponseFieldError, Status,
};

/// A complete representation. Keep body bytes for HEAD until encoding.
#[derive(Eq, PartialEq)]
pub struct Response {
    pub status: Status,
    pub body: Vec<u8>,
    content_type: ContentType,
    allow: Vec<Vec<u8>>,
    headers: Vec<(Vec<u8>, Vec<u8>)>,
}

impl std::fmt::Debug for Response {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Response(..)")
    }
}

impl Response {
    pub fn new(status: Status, body: Vec<u8>) -> Self {
        Self {
            status,
            body,
            content_type: ContentType::Binary,
            allow: Vec::new(),
            headers: Vec::new(),
        }
    }
    /// Caller-supplied JSON representation bytes; no parsing or serialization.
    pub fn json(status: Status, body: Vec<u8>) -> Self {
        let mut response = Self::new(status, body);
        response.content_type = ContentType::Json;
        response
    }
    pub fn text(status: Status, body: &str) -> Self {
        let mut response = Self::new(status, body.as_bytes().to_vec());
        response.content_type = ContentType::Text;
        response
    }
    pub fn content_type(&self) -> ContentType {
        self.content_type
    }

    /// Consume a response for a legacy binary adapter, discarding typed wire fields.
    /// Prefer encode() when content type or Allow must be preserved.
    pub fn into_parts(self) -> (Status, Vec<u8>) {
        (self.status, self.body)
    }

    pub fn encode(&self, close: bool, head_only: bool) -> Result<Vec<u8>, ResponseFieldError> {
        encode_response_headers(
            self.status,
            &self.body,
            close,
            head_only,
            self.content_type,
            &self.allow,
            &self.headers,
        )
    }
    /// Append one validated field. Failure leaves the response unchanged.
    pub fn append_header(&mut self, name: &[u8], value: &[u8]) -> Result<(), ResponseFieldError> {
        // Cap before copying caller bytes, including an individually oversized field.
        if self.headers.len() >= 32 || name.len() > 4096 || value.len() > 4096 {
            return Err(ResponseFieldError::HeaderLimit);
        }
        let mut candidate = self.headers.clone();
        candidate.push((name.to_vec(), value.to_vec()));
        validate_response_headers(&candidate)?;
        self.headers = candidate;
        Ok(())
    }
    pub fn headers(&self) -> &[(Vec<u8>, Vec<u8>)] {
        &self.headers
    }
    pub fn allow(&self) -> &[Vec<u8>] {
        &self.allow
    }
}

/// Captured raw segment; neither percent-decoded nor normalized.
#[derive(Debug, Eq, PartialEq)]
pub struct Param {
    pub name: Vec<u8>,
    pub value: Vec<u8>,
}

pub fn param<'a>(params: &'a [Param], name: &[u8]) -> Option<&'a [u8]> {
    for item in params {
        if item.name == name {
            return Some(item.value.as_slice());
        }
    }
    None
}

/// None declines the request. Err stops dispatch; the caller owns error policy.
pub trait Handler<C, E> {
    fn handle(
        &self,
        request: &Request,
        params: &[Param],
        context: &mut C,
    ) -> Result<Option<Response>, E>;

    /// Opt in to the winning registered pattern. Empty on decline, synthetic
    /// 405 or opaque handler. Wrappers must forward explicitly to preserve it.
    fn handle_selected(
        &self,
        request: &Request,
        params: &[Param],
        context: &mut C,
        selected: Option<&mut Vec<u8>>,
    ) -> Result<Option<Response>, E> {
        if let Some(pattern) = selected {
            pattern.clear();
        }
        self.handle(request, params, context)
    }
}

/// Adapt ordinary functions without requiring closures or shared mutable state.
pub type HandlerCallback<C, E> = fn(&Request, &[Param], &mut C) -> Result<Option<Response>, E>;

pub struct HandlerFn<C, E>(pub HandlerCallback<C, E>);

impl<C, E> Handler<C, E> for HandlerFn<C, E> {
    fn handle(
        &self,
        request: &Request,
        params: &[Param],
        context: &mut C,
    ) -> Result<Option<Response>, E> {
        (self.0)(request, params, context)
    }
}

/// A wrapper may invoke next, return early, or propagate a typed error.
pub trait Middleware<C, E> {
    fn handle(
        &self,
        request: &Request,
        params: &[Param],
        context: &mut C,
        next: &dyn Handler<C, E>,
    ) -> Result<Option<Response>, E>;
}

/// Explicit nesting fixes order: outer enters first and exits last.
pub struct Chain<M, H> {
    pub middleware: M,
    pub next: H,
}

impl<C, E, M: Middleware<C, E>, H: Handler<C, E>> Handler<C, E> for Chain<M, H> {
    fn handle(
        &self,
        request: &Request,
        params: &[Param],
        context: &mut C,
    ) -> Result<Option<Response>, E> {
        self.middleware.handle(request, params, context, &self.next)
    }
}

impl<M, H> Chain<M, H> {
    pub fn new(middleware: M, next: H) -> Self {
        Self { middleware, next }
    }
}

pub type MiddlewareCallback<C, E> =
    fn(&Request, &[Param], &mut C, &dyn Handler<C, E>) -> Result<Option<Response>, E>;
/// Adapt ordinary functions while retaining explicit next and wrapper order.
pub struct MiddlewareFn<C, E>(pub MiddlewareCallback<C, E>);
impl<C, E> Middleware<C, E> for MiddlewareFn<C, E> {
    fn handle(
        &self,
        request: &Request,
        params: &[Param],
        context: &mut C,
        next: &dyn Handler<C, E>,
    ) -> Result<Option<Response>, E> {
        (self.0)(request, params, context, next)
    }
}

pub type ErrorCallback<C, E> = fn(E, &Request, &mut C) -> Response;
/// Map typed application errors explicitly. Does not catch panics or transport errors.
pub struct Recover<H, C, E> {
    pub next: H,
    pub on_error: ErrorCallback<C, E>,
}
impl<H, C, E> Recover<H, C, E> {
    pub fn new(next: H, on_error: ErrorCallback<C, E>) -> Self {
        Self { next, on_error }
    }
}
impl<H: Handler<C, E>, C, E> Handler<C, E> for Recover<H, C, E> {
    fn handle(
        &self,
        request: &Request,
        params: &[Param],
        context: &mut C,
    ) -> Result<Option<Response>, E> {
        self.handle_selected(request, params, context, None)
    }

    fn handle_selected(
        &self,
        request: &Request,
        params: &[Param],
        context: &mut C,
        selected: Option<&mut Vec<u8>>,
    ) -> Result<Option<Response>, E> {
        match self
            .next
            .handle_selected(request, params, context, selected)
        {
            Ok(response) => Ok(response),
            Err(error) => Ok(Some((self.on_error)(error, request, context))),
        }
    }
}

/// A literal, segment-boundary prefix around a handler. Children see a relative
/// target with the raw query preserved and a fresh parameter scope.
pub struct Mount<H> {
    prefix: Vec<u8>,
    pub next: H,
}
impl<H> Mount<H> {
    /// Root is identity. Other prefixes have nonempty literal segments and no trailing slash.
    pub fn new(prefix: &[u8], next: H) -> Option<Self> {
        if prefix != b"/"
            && (!prefix.starts_with(b"/")
                || prefix[1..].split(|b| *b == b'/').any(|segment| {
                    segment.is_empty()
                        || segment == b"."
                        || segment == b".."
                        || !segment
                            .iter()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(*b, b'_' | b'-' | b'.'))
                }))
        {
            return None;
        }
        Some(Self {
            prefix: prefix.to_vec(),
            next,
        })
    }
}
impl<C, E, H: Handler<C, E>> Handler<C, E> for Mount<H> {
    fn handle(
        &self,
        request: &Request,
        params: &[Param],
        context: &mut C,
    ) -> Result<Option<Response>, E> {
        self.handle_selected(request, params, context, None)
    }

    fn handle_selected(
        &self,
        request: &Request,
        _params: &[Param],
        context: &mut C,
        mut selected: Option<&mut Vec<u8>>,
    ) -> Result<Option<Response>, E> {
        if let Some(pattern) = &mut selected {
            pattern.clear();
        }
        if self.prefix == b"/" {
            return self.next.handle_selected(request, &[], context, selected);
        }
        let path = request_path(request);
        if !path.starts_with(&self.prefix)
            || (path.len() != self.prefix.len() && path[self.prefix.len()] != b'/')
        {
            return Ok(None);
        }
        let mut target = if path.len() == self.prefix.len() {
            b"/".to_vec()
        } else {
            path[self.prefix.len()..].to_vec()
        };
        // Copy the delimiter as well, so an empty query stays distinct from no query.
        target.extend_from_slice(&request.target[path.len()..]);
        let child = Request {
            headers: request.headers.clone(),
            method: request.method.clone(),
            target,
            body: request.body.clone(),
            close: request.close,
        };
        let Some(pattern) = selected else {
            return self.next.handle(&child, &[], context);
        };
        let result = self
            .next
            .handle_selected(&child, &[], context, Some(pattern));
        if !pattern.is_empty() {
            let mut full = self.prefix.clone();
            full.extend_from_slice(pattern);
            *pattern = full;
        }
        result
    }
}

/// Ordered composition: only a decline calls the fallback with the original request.
/// Responses (including 405) and typed errors are final; no cross-group Allow union.
pub struct Fallback<A, B> {
    pub first: A,
    pub next: B,
}
impl<A, B> Fallback<A, B> {
    pub fn new(first: A, next: B) -> Self {
        Self { first, next }
    }
}
impl<C, E, A: Handler<C, E>, B: Handler<C, E>> Handler<C, E> for Fallback<A, B> {
    fn handle(
        &self,
        request: &Request,
        params: &[Param],
        context: &mut C,
    ) -> Result<Option<Response>, E> {
        self.handle_selected(request, params, context, None)
    }

    fn handle_selected(
        &self,
        request: &Request,
        params: &[Param],
        context: &mut C,
        mut selected: Option<&mut Vec<u8>>,
    ) -> Result<Option<Response>, E> {
        match self
            .first
            .handle_selected(request, params, context, selected.as_deref_mut())?
        {
            Some(response) => Ok(Some(response)),
            None => self
                .next
                .handle_selected(request, params, context, selected),
        }
    }
}

struct Route<H> {
    method: Vec<u8>,
    pattern: Vec<u8>,
    handler: H,
}

/// Routes run in insertion order until one returns Some. None reaches the caller.
/// Raw segments, no redirects. GET includes HEAD; `http()` opts into method errors.
pub struct Dispatcher<H> {
    routes: Vec<Route<H>>,
    http: bool,
}

impl<H> Default for Dispatcher<H> {
    fn default() -> Self {
        Self::new()
    }
}

impl<H> Dispatcher<H> {
    pub fn new() -> Self {
        Self {
            routes: Vec::new(),
            http: false,
        }
    }

    /// HTTP-aware routing: raw query ignored, 405/Allow, explicit HEAD before GET.
    /// `new` retains the legacy raw-target and fallthrough behavior.
    pub fn http() -> Self {
        Self {
            routes: Vec::new(),
            http: true,
        }
    }

    /// Reject malformed patterns and methods. Parameters use :name segments.
    pub fn route(&mut self, method: &[u8], pattern: &[u8], handler: H) -> bool {
        if method.is_empty()
            || !method.iter().all(|b| b.is_ascii_uppercase())
            || !valid_pattern(pattern)
        {
            return false;
        }
        self.routes.push(Route {
            method: method.to_vec(),
            pattern: pattern.to_vec(),
            handler,
        });
        true
    }
}

impl<C, E, H: Handler<C, E>> Handler<C, E> for Dispatcher<H> {
    fn handle(
        &self,
        request: &Request,
        params: &[Param],
        context: &mut C,
    ) -> Result<Option<Response>, E> {
        self.handle_selected(request, params, context, None)
    }

    fn handle_selected(
        &self,
        request: &Request,
        _params: &[Param],
        context: &mut C,
        mut selected: Option<&mut Vec<u8>>,
    ) -> Result<Option<Response>, E> {
        if let Some(pattern) = &mut selected {
            pattern.clear();
        }
        let path = if self.http {
            request_path(request)
        } else {
            request.target.as_slice()
        };
        let explicit_head = self.http
            && request.method == b"HEAD"
            && self
                .routes
                .iter()
                .any(|route| route.method == b"HEAD" && match_path(&route.pattern, path).is_some());
        let mut allowed: Vec<Vec<u8>> = Vec::new();
        let mut matched_method = false;
        for route in &self.routes {
            if let Some(params) = match_path(&route.pattern, path) {
                if !allowed.contains(&route.method) {
                    allowed.push(route.method.clone());
                }
                if route.method == b"GET" && !allowed.iter().any(|m| m == b"HEAD") {
                    allowed.push(b"HEAD".to_vec());
                }
                let matches = route.method == request.method
                    || (route.method == b"GET" && request.method == b"HEAD" && !explicit_head);
                if !matches {
                    continue;
                }
                matched_method = true;
                let result = route.handler.handle(request, &params, context);
                if !matches!(result, Ok(None)) {
                    if let Some(pattern) = selected {
                        pattern.extend_from_slice(&route.pattern);
                    }
                    return result;
                }
            }
        }
        if self.http && !matched_method && !allowed.is_empty() {
            let mut response = Response::new(Status::MethodNotAllowed, Vec::new());
            response.allow = allowed;
            return Ok(Some(response));
        }
        Ok(None)
    }
}

/// Raw origin path before the first question mark; no normalization.
pub fn request_path(request: &Request) -> &[u8] {
    let end = request
        .target
        .iter()
        .position(|b| *b == b'?')
        .unwrap_or(request.target.len());
    &request.target[..end]
}

/// Raw query bytes, without the question mark. Some(empty) preserves a trailing '?'.
pub fn request_query(request: &Request) -> Option<&[u8]> {
    request
        .target
        .iter()
        .position(|b| *b == b'?')
        .map(|index| &request.target[index + 1..])
}
/// UTF-8 view of the already parser-bounded body; no decoding or JSON parsing.
pub fn body_text(request: &Request) -> Option<&str> {
    std::str::from_utf8(&request.body).ok()
}
/// UTF-8 view of a raw named segment. Percent escapes remain literal.
pub fn param_text<'a>(params: &'a [Param], name: &[u8]) -> Option<&'a str> {
    std::str::from_utf8(param(params, name)?).ok()
}

fn valid_pattern(pattern: &[u8]) -> bool {
    if !pattern.starts_with(b"/") {
        return false;
    }
    let mut names: Vec<&[u8]> = Vec::new();
    for segment in pattern.split(|b| *b == b'/') {
        if segment.starts_with(b":") {
            let name = &segment[1..];
            if name.is_empty()
                || !name.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_')
                || names.contains(&name)
            {
                return false;
            }
            names.push(name);
        } else if segment
            .iter()
            .any(|b| matches!(*b, b':' | b'?' | b'#' | b'*'))
        {
            return false;
        }
    }
    true
}

fn match_path(pattern: &[u8], path: &[u8]) -> Option<Vec<Param>> {
    let mut params = Vec::new();
    let mut actual = path.split(|b| *b == b'/');
    for expected in pattern.split(|b| *b == b'/') {
        let segment = actual.next()?;
        if expected.starts_with(b":") {
            if segment.is_empty() {
                return None;
            }
            params.push(Param {
                name: expected[1..].to_vec(),
                value: segment.to_vec(),
            });
        } else if expected != segment {
            return None;
        }
    }
    if actual.next().is_some() {
        return None;
    }
    Some(params)
}

#[cfg(test)]
mod tests;

pub mod sse;

mod serving;
pub use serving::{
    serve_connection, ConcurrentFailure, ConcurrentReport, ConnectionEnd, ConnectionLimits,
    ConnectionReport, LoopbackServer, RequestStream, ServeError, ServerEnd, ServerLimits,
    ServerReport, Shutdown,
};

pub mod schema;

mod input;
pub use input::{
    decode_json_body, decoded_query, raw_query, JsonBodyError, QueryError, QueryField, QueryLimits,
    RawQueryField,
};

pub mod multipart;
