//! POST-only session cookies on a dedicated HTTPS origin.
use super::super::{Handler, Param, Response};
use super::{crypto, Digest, Sessions};
use pack_http::{Request, Status};

const PREFIX: &[u8] = b"__Host-session=";
const ATTRS: &[u8] = b"; Secure; HttpOnly; SameSite=Strict; Path=/";

/// Assert TrustedTls only from authenticated connection metadata. Never
/// infer it from request fields or the peer's loopback address.
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Transport {
    Untrusted,
    TrustedTls,
}

/// Separate from bearer sessions so a cookie cannot bypass CSRF via Bearer.
pub struct Cookies<P> {
    host: Vec<u8>,
    sessions: Sessions<(P, Digest)>,
}

impl<P: Copy> Cookies<P> {
    /// Pin one lowercase DNS host on the default HTTPS port.
    pub fn new(host: &[u8], limit: usize) -> Option<Self> {
        if host.len() > 253
            || host.split(|b| *b == b'.').any(|label| {
                label.is_empty()
                    || label.len() > 63
                    || label.starts_with(b"-")
                    || label.ends_with(b"-")
                    || !label
                        .iter()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
            })
        {
            return None;
        }
        Some(Self {
            host: host.to_vec(),
            sessions: Sessions::new(limit),
        })
    }

    /// Call only after authenticating the principal. Deliver the independent
    /// synchronizer in a non-cacheable response body, never a second cookie.
    pub fn issue(
        &mut self,
        transport: Transport,
        request: &Request,
        principal: P,
        lifetime: u64,
    ) -> Response {
        let Some(fields) = self.fields(transport, request) else {
            return denied();
        };
        if fields.cookie.is_some() || fields.csrf.is_some() {
            return denied();
        }
        let Ok(csrf) = crypto::generate() else {
            return unavailable();
        };
        let Ok(digest) = Digest::hash(csrf.as_bytes()) else {
            return unavailable();
        };
        let Ok(token) = self.sessions.issue((principal, digest), lifetime) else {
            return unavailable();
        };
        let mut response = Response::new(Status::Ok, csrf.as_bytes().to_vec());
        let mut cookie = PREFIX.to_vec();
        cookie.extend_from_slice(token.as_bytes());
        cookie.extend_from_slice(b"; Max-Age=");
        cookie.extend_from_slice(lifetime.to_string().as_bytes());
        cookie.extend_from_slice(ATTRS);
        if response.append_header(b"Set-Cookie", &cookie).is_err() {
            return unavailable();
        }
        no_store(response)
    }

    /// Invalidate all sessions for this principal, e.g. after a password reset.
    /// The browser may retain its now unusable cookie until Max-Age.
    pub fn revoke_all(&mut self, principal: P) -> usize
    where
        P: Eq,
    {
        let entries = &mut self.sessions.entries;
        let before = entries.len();
        entries.retain(|(_, grant)| grant.principal.0 != principal);
        before - entries.len()
    }

    fn fields<'a>(&self, transport: Transport, request: &'a Request) -> Option<Fields<'a>> {
        if transport != Transport::TrustedTls || request.method != b"POST" {
            return None;
        }
        let mut host = None;
        let mut origin = None;
        let mut site = None;
        let mut fields = Fields {
            cookie: None,
            csrf: None,
        };
        for (name, value) in &request.headers {
            let field = if name.eq_ignore_ascii_case(b"host") {
                &mut host
            } else if name.eq_ignore_ascii_case(b"origin") {
                &mut origin
            } else if name.eq_ignore_ascii_case(b"sec-fetch-site") {
                if value != b"same-origin" {
                    return None;
                }
                &mut site
            } else if name.eq_ignore_ascii_case(b"cookie") {
                &mut fields.cookie
            } else if name.eq_ignore_ascii_case(b"x-csrf-token") {
                &mut fields.csrf
            } else if name.eq_ignore_ascii_case(b"authorization") {
                return None;
            } else {
                continue;
            };
            if field.replace(value.as_slice()).is_some() {
                return None;
            }
        }
        if host? != self.host || origin?.strip_prefix(b"https://")? != self.host {
            return None;
        }
        Some(fields)
    }
}

struct Fields<'a> {
    cookie: Option<&'a [u8]>,
    csrf: Option<&'a [u8]>,
}

/// Construct from the actual connection for each dispatch.
pub struct Browser<'a, P, C> {
    pub transport: Transport,
    pub cookies: &'a mut Cookies<P>,
    pub app: &'a mut C,
}

pub enum CookieRoute<P, C> {
    Post {
        permit: fn(P, &[Param], &C) -> bool,
        endpoint: fn(P, &[Param], &mut C) -> Response,
    },
    Logout,
}

impl<P: Copy, C, E> Handler<Browser<'_, P, C>, E> for CookieRoute<P, C> {
    fn handle(
        &self,
        request: &Request,
        params: &[Param],
        context: &mut Browser<'_, P, C>,
    ) -> Result<Option<Response>, E> {
        Ok(Some(
            self.respond(request, params, context)
                .unwrap_or_else(denied),
        ))
    }
}

impl<P: Copy, C> CookieRoute<P, C> {
    fn respond(
        &self,
        request: &Request,
        params: &[Param],
        context: &mut Browser<'_, P, C>,
    ) -> Option<Response> {
        let fields = context.cookies.fields(context.transport, request)?;
        let token = fields.cookie?.strip_prefix(PREFIX)?;
        let csrf = fields.csrf?;
        if token.len() != 64 || csrf.len() != 64 {
            return None;
        }
        let sessions = &mut context.cookies.sessions;
        let (principal, expected) = Sessions::verify(token, sessions)?.principal;
        if !expected.matches(&Digest::hash(csrf).ok()?) {
            return None;
        }
        match self {
            Self::Post { permit, endpoint } => {
                if !permit(principal, params, context.app) {
                    return None;
                }
                Some(no_store(endpoint(principal, params, context.app)))
            }
            Self::Logout => {
                if sessions.revoke(token) != Ok(true) {
                    return Some(unavailable());
                }
                let mut clear = PREFIX.to_vec();
                clear.extend_from_slice(b"; Max-Age=0");
                clear.extend_from_slice(ATTRS);
                let mut response = Response::text(Status::Ok, "");
                if response.append_header(b"Set-Cookie", &clear).is_err() {
                    return Some(unavailable());
                }
                Some(no_store(response))
            }
        }
    }
}

fn denied() -> Response {
    no_store(Response::text(Status::Forbidden, ""))
}

fn unavailable() -> Response {
    Response::text(Status::ServiceUnavailable, "")
}

fn no_store(mut response: Response) -> Response {
    if response
        .append_header(b"Cache-Control", b"no-store")
        .is_err()
    {
        return unavailable();
    }
    response
}
