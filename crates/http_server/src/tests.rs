use super::*;
use pack_http::{encode_response, RequestParser};

fn request(method: &str, path: &str) -> Request {
    let wire = format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\n\r\n");
    RequestParser::new(8192, 256)
        .push(wire.as_bytes())
        .unwrap()
        .1
        .unwrap()
}

#[derive(Default)]
struct Recorder {
    events: Vec<&'static str>,
}

fn decline(_: &Request, _: &[Param], c: &mut Recorder) -> Result<Option<Response>, ()> {
    c.events.push("decline");
    Ok(None)
}
fn reply(_: &Request, params: &[Param], c: &mut Recorder) -> Result<Option<Response>, ()> {
    c.events.push("reply");
    Ok(Some(Response::new(
        Status::Ok,
        param(params, b"id").unwrap_or(b"ok").to_vec(),
    )))
}
fn fail(_: &Request, _: &[Param], c: &mut Recorder) -> Result<Option<Response>, ()> {
    c.events.push("error");
    Err(())
}
struct Record {
    enter: &'static str,
    exit: &'static str,
    stop: bool,
}
impl Middleware<Recorder, ()> for Record {
    fn handle(
        &self,
        r: &Request,
        p: &[Param],
        c: &mut Recorder,
        next: &dyn Handler<Recorder, ()>,
    ) -> Result<Option<Response>, ()> {
        c.events.push(self.enter);
        let result = if self.stop {
            Ok(Some(Response::new(Status::NotFound, Vec::new())))
        } else {
            next.handle(r, p, c)
        };
        c.events.push(self.exit);
        result
    }
}

#[test]
fn middleware_order_and_route_fallthrough() {
    let mut mux = Dispatcher::new();
    assert!(mux.route(b"GET", b"/notes/:id", HandlerFn(decline)));
    assert!(mux.route(b"GET", b"/notes/:id", HandlerFn(reply)));
    assert!(mux.route(b"GET", b"/notes/:id", HandlerFn(fail)));
    let handler = Chain {
        middleware: Record {
            enter: "a+",
            exit: "a-",
            stop: false,
        },
        next: Chain {
            middleware: Record {
                enter: "b+",
                exit: "b-",
                stop: false,
            },
            next: mux,
        },
    };
    let mut c = Recorder::default();
    let response = handler
        .handle(&request("GET", "/notes/42"), &[], &mut c)
        .unwrap()
        .unwrap();
    assert_eq!(response.body, b"42");
    assert_eq!(c.events, ["a+", "b+", "decline", "reply", "b-", "a-"]);
}

#[test]
fn short_circuit_and_errors_stop_next() {
    let handler = Chain {
        middleware: Record {
            enter: "a+",
            exit: "a-",
            stop: true,
        },
        next: HandlerFn(fail),
    };
    let mut c = Recorder::default();
    assert_eq!(
        handler
            .handle(&request("GET", "/"), &[], &mut c)
            .unwrap()
            .unwrap()
            .status,
        Status::NotFound
    );
    assert_eq!(c.events, ["a+", "a-"]);
    let mut mux = Dispatcher::new();
    assert!(mux.route(b"GET", b"/", HandlerFn(fail)));
    assert!(mux.route(b"GET", b"/", HandlerFn(reply)));
    c.events.clear();
    assert_eq!(mux.handle(&request("GET", "/"), &[], &mut c), Err(()));
    assert_eq!(c.events, ["error"]);
}

#[test]
fn method_path_matching_and_head_representation() {
    let mut mux = Dispatcher::new();
    assert!(mux.route(b"GET", b"/notes/:id", HandlerFn(reply)));
    let mut c = Recorder::default();
    for path in [
        "/notes",
        "/notes/",
        "/notes/42/",
        "/notes/42/more",
        "/other/42",
    ] {
        assert!(mux
            .handle(&request("GET", path), &[], &mut c)
            .unwrap()
            .is_none());
    }
    assert!(mux
        .handle(&request("POST", "/notes/42"), &[], &mut c)
        .unwrap()
        .is_none());
    for method in ["GET", "HEAD"] {
        let response = mux
            .handle(&request(method, "/notes/42"), &[], &mut c)
            .unwrap()
            .unwrap();
        assert_eq!(response.body, b"42");
        let wire = encode_response(response.status, &response.body, false, method == "HEAD");
        assert!(wire
            .windows(b"Content-Length: 2".len())
            .any(|w| w == b"Content-Length: 2"));
        assert!(wire.ends_with(if method == "HEAD" { b"\r\n\r\n" } else { b"42" }));
    }
    for raw in ["42?x=1", "%34%32"] {
        let response = mux
            .handle(&request("GET", &format!("/notes/{raw}")), &[], &mut c)
            .unwrap()
            .unwrap();
        assert_eq!(response.body, raw.as_bytes());
    }
}

#[test]
fn invalid_patterns_and_declined_route_leave_fallback_to_caller() {
    let mut mux = Dispatcher::new();
    for pattern in [
        "notes/:id",
        "/notes/:",
        "/:id/:id",
        "/:bad-name",
        "/a*b",
        "/a?b",
    ] {
        assert!(!mux.route(b"GET", pattern.as_bytes(), HandlerFn(reply)));
    }
    assert!(!mux.route(b"get", b"/", HandlerFn(reply)));
    assert!(mux.route(b"GET", b"/notes/:id", HandlerFn(decline)));
    let mut c = Recorder::default();
    assert!(mux
        .handle(&request("GET", "/notes/1"), &[], &mut c)
        .unwrap()
        .is_none());
    assert_eq!(c.events, ["decline"]);
}

#[test]
fn http_mode_method_errors_query_paths_and_declines() {
    let mut mux = Dispatcher::http();
    assert!(mux.route(b"GET", b"/notes/:id", HandlerFn(reply)));
    assert!(mux.route(b"POST", b"/notes/:id", HandlerFn(reply)));
    assert!(mux.route(b"GET", b"/notes/:id", HandlerFn(reply)));
    let mut c = Recorder::default();
    let response = mux
        .handle(&request("PUT", "/notes/42?view=short"), &[], &mut c)
        .unwrap()
        .unwrap();
    assert_eq!(response.status, Status::MethodNotAllowed);
    assert_eq!(
        response.allow(),
        &[b"GET".to_vec(), b"HEAD".to_vec(), b"POST".to_vec()]
    );
    assert!(c.events.is_empty());
    assert!(response
        .encode(false, false)
        .unwrap()
        .windows(b"Allow: GET, HEAD, POST\r\n".len())
        .any(|w| w == b"Allow: GET, HEAD, POST\r\n"));
    let response = mux
        .handle(&request("GET", "/notes/42?view=short"), &[], &mut c)
        .unwrap()
        .unwrap();
    assert_eq!(response.body, b"42");
    assert!(mux
        .handle(&request("PUT", "/missing"), &[], &mut c)
        .unwrap()
        .is_none());
    let mut declined = Dispatcher::http();
    assert!(declined.route(b"GET", b"/notes/:id", HandlerFn(decline)));
    assert!(declined.route(b"POST", b"/notes/:id", HandlerFn(reply)));
    assert!(declined
        .handle(&request("GET", "/notes/1"), &[], &mut c)
        .unwrap()
        .is_none());
}

#[test]
fn http_mode_explicit_head_wins_and_keeps_its_decline() {
    let mut mux = Dispatcher::http();
    assert!(mux.route(b"GET", b"/", HandlerFn(fail)));
    assert!(mux.route(b"HEAD", b"/", HandlerFn(reply)));
    let mut c = Recorder::default();
    let response = mux
        .handle(&request("HEAD", "/"), &[], &mut c)
        .unwrap()
        .unwrap();
    assert_eq!(response.body, b"ok");
    assert_eq!(c.events, ["reply"]);
    let mut mux = Dispatcher::http();
    assert!(mux.route(b"GET", b"/", HandlerFn(fail)));
    assert!(mux.route(b"HEAD", b"/", HandlerFn(decline)));
    c.events.clear();
    assert!(mux
        .handle(&request("HEAD", "/"), &[], &mut c)
        .unwrap()
        .is_none());
    assert_eq!(c.events, ["decline"]);
}

fn record_function(
    r: &Request,
    p: &[Param],
    c: &mut Recorder,
    next: &dyn Handler<Recorder, ()>,
) -> Result<Option<Response>, ()> {
    c.events.push("fn+");
    let result = next.handle(r, p, c);
    c.events.push("fn-");
    result
}
fn recover_error(_: (), _: &Request, c: &mut Recorder) -> Response {
    c.events.push("recover");
    Response::text(Status::InternalServerError, "application error")
}

#[test]
fn function_middleware_and_recovery_have_explicit_order() {
    let app = Recover::new(
        Chain::new(MiddlewareFn(record_function), HandlerFn(fail)),
        recover_error,
    );
    let mut c = Recorder::default();
    let response = app
        .handle(&request("GET", "/"), &[], &mut c)
        .unwrap()
        .unwrap();
    assert_eq!(response.status, Status::InternalServerError);
    assert_eq!(c.events, ["fn+", "error", "fn-", "recover"]);
    let app = Recover::new(HandlerFn(decline), recover_error);
    c.events.clear();
    assert!(app
        .handle(&request("GET", "/"), &[], &mut c)
        .unwrap()
        .is_none());
    assert_eq!(c.events, ["decline"]);
}

#[test]
fn request_views_and_representation_helpers_are_raw_and_bounded() {
    let mut r = request("GET", "/hello/Ada?view=short&view=full");
    assert_eq!(request_path(&r), b"/hello/Ada");
    assert_eq!(request_query(&r), Some(b"view=short&view=full".as_slice()));
    assert_eq!(request_query(&request("GET", "/?")), Some(b"".as_slice()));
    assert_eq!(request_query(&request("GET", "/")), None);
    r.body = b"sample".to_vec();
    assert_eq!(body_text(&r), Some("sample"));
    r.body = vec![255];
    assert_eq!(body_text(&r), None);
    let params = vec![Param {
        name: b"name".to_vec(),
        value: b"%41da".to_vec(),
    }];
    assert_eq!(param_text(&params, b"name"), Some("%41da"));
    assert_eq!(param_text(&params, b"missing"), None);
    let json = Response::json(Status::Ok, b"{}".to_vec());
    let wire = json.encode(false, true).unwrap();
    assert!(wire
        .windows(b"Content-Type: application/json".len())
        .any(|w| w == b"Content-Type: application/json"));
    assert!(wire
        .windows(b"Content-Length: 2".len())
        .any(|w| w == b"Content-Length: 2"));
    assert!(wire.ends_with(b"\r\n\r\n"));
    assert_eq!(
        Response::text(Status::Ok, "hello").content_type(),
        ContentType::Text
    );
}
