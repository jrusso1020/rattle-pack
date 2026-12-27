#![cfg(feature = "openssl-sessions")]

use pack_http::{Request, RequestParser, Status};
use pack_http_server::auth::sessions::cookies::Transport::{TrustedTls, Untrusted};
use pack_http_server::auth::sessions::cookies::{Browser, CookieRoute, Cookies};
use pack_http_server::{Handler, Response};

const ORIGIN: &str = "Origin: https://app.test\r\n";

fn request(headers: &str) -> Request {
    let wire =
        format!("POST /save HTTP/1.1\r\nHost: app.test\r\nContent-Length: 0\r\n{headers}\r\n");
    RequestParser::new(2048, 0)
        .push(wire.as_bytes())
        .unwrap()
        .1
        .unwrap()
}

fn issue(store: &mut Cookies<u8>, id: u8) -> (String, String) {
    let response = store.issue(TrustedTls, &request(ORIGIN), id, 120);
    assert_eq!(response.status, Status::Ok);
    let cookie = std::str::from_utf8(&response.headers()[0].1).unwrap();
    let pair = cookie
        .strip_suffix("; Max-Age=120; Secure; HttpOnly; SameSite=Strict; Path=/")
        .unwrap();
    assert!(pair.starts_with("__Host-session="));
    assert_eq!(response.headers()[1].1, b"no-store");
    assert_eq!(response.body.len(), 64);
    (
        format!("Cookie: {pair}\r\n"),
        format!(
            "X-CSRF-Token: {}\r\n",
            String::from_utf8(response.body).unwrap()
        ),
    )
}

fn invoke(route: CookieRoute<u8, usize>, ctx: &mut Browser<'_, u8, usize>, fields: &str) -> Status {
    let result: Result<_, ()> = route.handle(&request(fields), &[], ctx);
    let response = result.unwrap().unwrap();
    if response.status == Status::Forbidden {
        assert!(response.body.is_empty());
        assert_eq!(response.headers().len(), 1);
        assert_eq!(response.headers()[0].1, b"no-store");
    }
    response.status
}

#[test]
fn issuance_requires_tls_and_a_clean_same_origin_request() {
    let mut store = Cookies::new(b"app.test", 1).unwrap();
    for (transport, fields) in [
        (
            Untrusted,
            "Origin: https://app.test\r\nX-Forwarded-Proto: https\r\n",
        ),
        (TrustedTls, ""),
        (TrustedTls, "Origin: https://app.test.invalid\r\n"),
        (
            TrustedTls,
            "Origin: https://app.test\r\nCookie: old=value\r\n",
        ),
        (
            TrustedTls,
            "Origin: https://app.test\r\nAuthorization: Bearer token\r\n",
        ),
    ] {
        assert_eq!(
            store.issue(transport, &request(fields), 1, 120).status,
            Status::Forbidden
        );
    }
    let mut wrong_host = request(ORIGIN);
    wrong_host.headers[0].1 = b"other.test".to_vec();
    assert_eq!(
        store.issue(TrustedTls, &wrong_host, 1, 120).status,
        Status::Forbidden
    );
    issue(&mut store, 1);
}

#[test]
fn failed_logout_does_not_revoke_and_tokens_are_session_bound() {
    let mut store = Cookies::new(b"app.test", 2).unwrap();
    let (cookie, csrf) = issue(&mut store, 1);
    let (guest, other) = issue(&mut store, 2);
    let mut ctx = Browser {
        transport: Untrusted,
        cookies: &mut store,
        app: &mut 0,
    };
    let valid = format!("{ORIGIN}{cookie}{csrf}");
    let logout =
        |ctx: &mut Browser<'_, u8, usize>, fields: &str| invoke(CookieRoute::Logout, ctx, fields);
    assert_eq!(logout(&mut ctx, &valid), Status::Forbidden);
    ctx.transport = TrustedTls;
    for fields in [
        format!("{ORIGIN}{cookie}"),
        format!("{ORIGIN}{cookie}{other}"),
        format!(
            "{ORIGIN}Cookie: __Host-session={}\r\n{csrf}",
            "0".repeat(64)
        ),
        format!("{cookie}{csrf}Origin: https://other.test\r\n"),
        format!("{valid}Sec-Fetch-Site: cross-site\r\n"),
        format!("{valid}Authorization: Bearer token\r\n"),
        format!("{valid}{cookie}"),
        format!("{valid}{csrf}"),
        format!("{valid}{ORIGIN}"),
        format!("{ORIGIN}{}{csrf}", cookie.replace("\r\n", "; second=1\r\n")),
    ] {
        assert_eq!(logout(&mut ctx, &fields), Status::Forbidden);
    }
    let save = || CookieRoute::Post {
        permit: |id, _, _| id == 1,
        endpoint: |_, _, count: &mut usize| {
            *count += 1;
            Response::text(Status::Ok, "")
        },
    };
    assert_eq!(
        invoke(save(), &mut ctx, &format!("{ORIGIN}{guest}{other}")),
        Status::Forbidden
    );
    assert_eq!(invoke(save(), &mut ctx, &valid), Status::Ok);
    assert_eq!(logout(&mut ctx, &valid), Status::Ok);
    assert_eq!(invoke(save(), &mut ctx, &valid), Status::Forbidden);
    assert_eq!(*ctx.app, 1);
    assert_eq!(
        logout(&mut ctx, &format!("{ORIGIN}{guest}{other}")),
        Status::Ok
    );
}

#[test]
fn sessions_for_the_same_principal_have_distinct_csrf_and_revoke_together() {
    let mut store = Cookies::new(b"app.test", 3).unwrap();
    let (a, first) = issue(&mut store, 1);
    let (b, second) = issue(&mut store, 1);
    let (c, other) = issue(&mut store, 2);
    let mut ctx = Browser {
        transport: TrustedTls,
        cookies: &mut store,
        app: &mut 0,
    };
    let logout = |ctx: &mut Browser<'_, u8, usize>, cookie: &str, csrf: &str| {
        invoke(CookieRoute::Logout, ctx, &format!("{ORIGIN}{cookie}{csrf}"))
    };
    assert_eq!(logout(&mut ctx, &a, &second), Status::Forbidden);
    assert_eq!(ctx.cookies.revoke_all(1), 2);
    assert_eq!(logout(&mut ctx, &a, &first), Status::Forbidden);
    assert_eq!(logout(&mut ctx, &b, &second), Status::Forbidden);
    assert_eq!(logout(&mut ctx, &c, &other), Status::Ok);
}
