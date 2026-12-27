//! In-process only. Simulate a trusted TLS terminator and an authenticated login.
use pack_http::{Request, RequestParser, Status};
use pack_http_server::auth::sessions::cookies::{Browser, CookieRoute, Cookies, Transport};
use pack_http_server::{Dispatcher, Handler, Response};

fn post(path: &str, fields: &[u8]) -> Request {
    let mut wire = format!("POST /{path} HTTP/1.1\r\nHost: app.test\r\nOrigin: https://app.test\r\nContent-Length: 0\r\n").into_bytes();
    wire.extend_from_slice(fields);
    wire.extend_from_slice(b"\r\n");
    RequestParser::new(1024, 0).push(&wire).unwrap().1.unwrap()
}

fn main() {
    let mut cookies = Cookies::new(b"app.test", 4).unwrap();
    let tls = Transport::TrustedTls;
    let login = cookies.issue(tls, &post("login", b""), 7u32, 300);
    assert_eq!(login.status, Status::Ok);
    let cookie = &login.headers()[0].1;
    let mut fields = b"Cookie: ".to_vec();
    fields.extend_from_slice(cookie.split(|b| *b == b';').next().unwrap());
    fields.extend_from_slice(b"\r\nX-CSRF-Token: ");
    fields.extend_from_slice(&login.body);
    fields.extend_from_slice(b"\r\n");

    let mut routes = Dispatcher::http();
    let save = CookieRoute::Post {
        permit: |id, _, _| id == 7,
        endpoint: |_, _, count: &mut usize| {
            *count += 1;
            Response::text(Status::Ok, "saved")
        },
    };
    assert!(routes.route(b"POST", b"/save", save));
    assert!(routes.route(b"POST", b"/logout", CookieRoute::Logout));
    let mut count = 0;
    let mut forged = fields.clone();
    let last = forged.len() - 3;
    forged[last] = if forged[last] == b'0' { b'1' } else { b'0' };
    let mut cross_site = fields.clone();
    cross_site.extend_from_slice(b"Sec-Fetch-Site: cross-site\r\n");
    for (path, headers, expected) in [
        ("save", &forged, Status::Forbidden),
        ("save", &cross_site, Status::Forbidden),
        ("save", &fields, Status::Ok),
        ("logout", &fields, Status::Ok),
        ("save", &fields, Status::Forbidden),
    ] {
        let request = post(path, headers);
        let mut context = Browser {
            transport: tls,
            cookies: &mut cookies,
            app: &mut count,
        };
        let result: Result<_, ()> = routes.handle(&request, &[], &mut context);
        let response = result.unwrap().unwrap();
        assert_eq!(response.status, expected);
        if path == "logout" {
            assert_eq!(
                response.headers()[0].1,
                b"__Host-session=; Max-Age=0; Secure; HttpOnly; SameSite=Strict; Path=/"
            );
        }
    }
    assert_eq!(count, 1);
    println!("Saved once, logged out and denied replay.");
}
