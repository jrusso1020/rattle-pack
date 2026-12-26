//! Public fixtures only. Run with cargo run --offline -p pack_http_server --example protected
use pack_http::{RequestParser, Status};
use pack_http_server::auth::{Grant, Protected};
use pack_http_server::{param, Dispatcher, Handler, Param, Response};

// A synthetic lookup, with no signatures, user records or real credentials.
fn verify(token: &[u8], _: &()) -> Option<Grant<u8>> {
    let (principal, expires_at) = match token {
        b"demo-blue" => (1, 101),
        b"demo-red" => (2, 101),
        b"demo-old" => (1, 100),
        _ => return None,
    };
    Some(Grant {
        principal,
        expires_at,
    })
}

fn permit(team: &u8, params: &[Param], _: &()) -> bool {
    *team == 1 && param(params, b"team") == Some(b"blue".as_slice())
}

fn report(_: &u8, _: &[Param], _: &mut ()) -> Response {
    Response::text(Status::Ok, "Open tickets: 3")
}

fn clock() -> Option<u64> {
    Some(100)
}

fn main() {
    let mut routes = Dispatcher::http();
    let guard = Protected {
        verify,
        now: clock,
        permit,
        endpoint: report,
    };
    assert!(routes.route(b"GET", b"/reports/:team", guard));
    for (team, token, expected) in [
        ("blue", "demo-blue", Status::Ok),
        ("red", "demo-blue", Status::Forbidden),
        ("blue", "demo-red", Status::Forbidden),
        ("blue", "demo-old", Status::Unauthorized),
        ("blue", "demo-blueX", Status::Unauthorized),
    ] {
        let wire = format!(
            "GET /reports/{team} HTTP/1.1\r\nHost: local\r\nAuthorization: Bearer {token}\r\n\r\n"
        );
        let request = RequestParser::new(1024, 0)
            .push(wire.as_bytes())
            .unwrap()
            .1
            .unwrap();
        let result: Result<_, ()> = routes.handle(&request, &[], &mut ());
        let response = result.unwrap().unwrap();
        assert_eq!(response.status, expected);
        println!(
            "{}",
            String::from_utf8(response.encode(true, false).unwrap()).unwrap()
        );
    }
}
