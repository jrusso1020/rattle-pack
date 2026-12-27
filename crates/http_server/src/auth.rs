//! Bearer-only route guard. The application supplies trusted verification,
//! time and policy. For opaque tokens see the optional sessions adapter. See sessions::cookies for protected POSTs.
#[cfg(feature = "openssl-sessions")]
pub mod sessions;

use super::{Handler, Param, Response};
use pack_http::{Request, Status};

/// A verifier must authenticate the exact token for this service before
/// returning a principal and an exclusive expiration in Unix seconds.
/// Return None on any failure. Never log or retain the borrowed credential.
pub type Verify<C, P> = fn(&[u8], &C) -> Option<Grant<P>>;

pub struct Grant<P> {
    pub principal: P,
    pub expires_at: u64,
}

/// Register this handler directly on a protected route. Neither denial nor
/// success can decline into another handler. No identity survives in the guard.
pub struct Protected<C, P> {
    pub verify: Verify<C, P>,
    /// Trusted Unix seconds sampled after verification. None fails closed.
    pub now: fn() -> Option<u64>,
    /// Authorize the verified principal for these raw route captures.
    pub permit: fn(&P, &[Param], &C) -> bool,
    pub endpoint: fn(&P, &[Param], &mut C) -> Response,
}

impl<C, P, E> Handler<C, E> for Protected<C, P> {
    fn handle(
        &self,
        request: &Request,
        params: &[Param],
        context: &mut C,
    ) -> Result<Option<Response>, E> {
        let mut response = self.respond(request, params, context);
        if response
            .append_header(b"Cache-Control", b"no-store")
            .is_err()
        {
            return Ok(Some(Response::text(Status::InternalServerError, "")));
        }
        Ok(Some(response))
    }
}

impl<C, P> Protected<C, P> {
    fn respond(&self, request: &Request, params: &[Param], context: &mut C) -> Response {
        let Some(token) = bearer(request) else {
            return unauthorized();
        };
        let Some(grant) = (self.verify)(token, context) else {
            return unauthorized();
        };
        let Some(now) = (self.now)() else {
            return Response::text(Status::ServiceUnavailable, "");
        };
        if now >= grant.expires_at {
            return unauthorized();
        }
        if !(self.permit)(&grant.principal, params, context) {
            return Response::text(Status::Forbidden, "");
        }
        (self.endpoint)(&grant.principal, params, context)
    }
}

fn unauthorized() -> Response {
    let mut response = Response::text(Status::Unauthorized, "");
    if response
        .append_header(b"WWW-Authenticate", b"Bearer")
        .is_err()
    {
        return Response::text(Status::InternalServerError, "");
    }
    response
}

// Strict RFC 6750 subset on parser-trimmed bytes. No joining or copying.
fn bearer(request: &Request) -> Option<&[u8]> {
    let mut found = None;
    for (name, value) in &request.headers {
        if name.eq_ignore_ascii_case(b"cookie") {
            return None;
        }
        if name.eq_ignore_ascii_case(b"authorization") {
            if found.is_some()
                || value.len() <= 7
                || value.len() > 7 + 512
                || !value[..7].eq_ignore_ascii_case(b"Bearer ")
            {
                return None;
            }
            let token = &value[7..];
            if !token
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || matches!(*b, b'-' | b'_' | b'.' | b'~'))
            {
                return None;
            }
            found = Some(token);
        }
    }
    found
}
