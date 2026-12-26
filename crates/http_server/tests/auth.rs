use pack_http::{RequestParser, Status};
use pack_http_server::auth::{Grant, Protected};
use pack_http_server::{Dispatcher, Handler, Response};

fn guard() -> Protected<usize, bool> {
    Protected {
        verify: |token, _| {
            let (principal, expires_at) = match token {
                b"fixture" => (true, 101),
                b"guest" => (false, 101),
                b"expired" => (true, 100),
                _ => return None,
            };
            Some(Grant {
                principal,
                expires_at,
            })
        },
        now: || Some(100),
        permit: |allowed, _, _| *allowed,
        endpoint: |_, _, count| {
            *count += 1;
            Response::text(Status::Ok, "private")
        },
    }
}

fn dispatch(route: Protected<usize, bool>, fields: &str, count: &mut usize) -> Response {
    let mut routes = Dispatcher::http();
    assert!(routes.route(b"GET", b"/private", route));
    let wire = format!("GET /private HTTP/1.1\r\nHost: local\r\n{fields}\r\n");
    let request = RequestParser::new(2048, 0)
        .push(wire.as_bytes())
        .unwrap()
        .1
        .unwrap();
    let result: Result<_, ()> = routes.handle(&request, &[], count);
    result.unwrap().unwrap()
}

#[test]
fn rejects_ambiguous_or_invalid_input_before_verification() {
    let oversized = format!("Authorization: Bearer {}\r\n", "a".repeat(513));
    for fields in [
        "",
        "Cookie: session=fixture\r\n",
        "Authorization: Bearer fixture\r\ncOokie: session=forged\r\n",
        "Authorization: Bearer fixture\r\nauthorization: Bearer fixture\r\n",
        "Authorization: Basic fixture\r\n",
        "Authorization: Bearer \r\n",
        "Authorization: Bearer  fixture\r\n",
        "Authorization: Bearer fixture,other\r\n",
        &oversized,
    ] {
        let mut route = guard();
        route.verify = |_, _| panic!("invalid input reached verifier");
        assert_eq!(dispatch(route, fields, &mut 0).status, Status::Unauthorized);
    }
    let mut route = guard();
    route.verify = |token, _| {
        Some(Grant {
            principal: token.len() == 512,
            expires_at: 101,
        })
    };
    let limit = format!("Authorization: Bearer {}\r\n", "a".repeat(512));
    assert_eq!(dispatch(route, &limit, &mut 0).status, Status::Ok);
}

#[test]
fn checks_each_request_and_keeps_denials_generic() {
    let mut calls = 0;
    for (token, expected) in [
        ("fixture", Status::Ok),
        ("fixtureX", Status::Unauthorized),
        ("expired", Status::Unauthorized),
        ("guest", Status::Forbidden),
    ] {
        let fields = format!("AUTHORIZATION: bEarEr {token}\r\n");
        let response = dispatch(guard(), &fields, &mut calls);
        assert_eq!(calls, 1);
        assert_eq!(response.status, expected);
        let wire = String::from_utf8(response.encode(true, false).unwrap()).unwrap();
        assert!(wire.contains("\r\nCache-Control: no-store\r\n"));
        assert_eq!(
            wire.contains("\r\nWWW-Authenticate: Bearer\r\n"),
            expected == Status::Unauthorized
        );
        assert!(!wire.contains(token));
        assert_eq!(response.body.is_empty(), expected != Status::Ok);
    }
    let mut route = guard();
    route.now = || None;
    let response = dispatch(route, "Authorization: Bearer fixture\r\n", &mut calls);
    assert_eq!(response.status, Status::ServiceUnavailable);
    assert_eq!(calls, 1);
}
