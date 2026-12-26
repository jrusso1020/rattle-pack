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

fn target_and_body(r: &Request, p: &[Param], _: &mut Recorder) -> Result<Option<Response>, ()> {
    assert!(p.is_empty());
    assert_eq!(r.method, b"POST");
    assert_eq!(r.body, b"sample");
    assert!(r.close);
    Ok(Some(Response::new(Status::Ok, r.target.clone())))
}

#[test]
fn mounts_validate_prefixes_and_preserve_request_fields() {
    for prefix in [
        "", "api", "/api/", "/api//v1", "/:id", "/a*b", "/a?b", "/a#b", "/%61", "/./a", "/a/..",
        "/café",
    ] {
        assert!(Mount::new(prefix.as_bytes(), HandlerFn(reply)).is_none());
    }
    let child = Mount::new(b"/v1", HandlerFn(target_and_body)).unwrap();
    let mounted = Mount::new(b"/api", child).unwrap();
    let mut r = request("POST", "/api/v1/echo/?a=1&a=2&b=%41");
    r.body = b"sample".to_vec();
    r.close = true;
    let inherited = [Param {
        name: b"id".to_vec(),
        value: b"parent".to_vec(),
    }];
    let response = mounted
        .handle(&r, &inherited, &mut Recorder::default())
        .unwrap()
        .unwrap();
    assert_eq!(response.body, b"/echo/?a=1&a=2&b=%41");
    assert_eq!(r.target, b"/api/v1/echo/?a=1&a=2&b=%41");
    assert_eq!(r.body, b"sample");
    let root = Mount::new(b"/", HandlerFn(target_and_body)).unwrap();
    assert_eq!(
        root.handle(&r, &inherited, &mut Recorder::default())
            .unwrap()
            .unwrap()
            .body,
        r.target
    );
}

#[test]
fn mount_roots_boundaries_and_raw_captures() {
    let mut routes = Dispatcher::http();
    assert!(routes.route(b"GET", b"/", HandlerFn(reply)));
    assert!(routes.route(b"GET", b"/notes/:id", HandlerFn(reply)));
    let group = Mount::new(b"/api/v1", routes).unwrap();
    let mut c = Recorder::default();
    for path in ["/api/v1", "/api/v1/", "/api/v1?", "/api/v1/?x=1"] {
        assert_eq!(
            group
                .handle(&request("GET", path), &[], &mut c)
                .unwrap()
                .unwrap()
                .body,
            b"ok"
        );
    }
    for path in [
        "/api/v10/notes/42",
        "/api",
        "/API/v1/",
        "/api/v1//",
        "/api/v1/notes/",
        "/api/v1/notes/42/",
    ] {
        assert!(group
            .handle(&request("GET", path), &[], &mut c)
            .unwrap()
            .is_none());
    }
    assert_eq!(
        group
            .handle(&request("GET", "/api/v1/notes/%34%32?x=1"), &[], &mut c)
            .unwrap()
            .unwrap()
            .body,
        b"%34%32"
    );
    let legacy = Mount::new(b"/api", HandlerFn(empty_query)).unwrap();
    assert!(legacy
        .handle(&request("GET", "/api?"), &[], &mut c)
        .unwrap()
        .is_some());
}

#[test]
fn mounted_middleware_scope_order_and_original_fallback() {
    let mut child = Dispatcher::http();
    assert!(child.route(b"GET", b"/notes/:id", HandlerFn(decline)));
    let group = Mount::new(
        b"/api",
        Chain::new(
            Record {
                enter: "group+",
                exit: "group-",
                stop: false,
            },
            child,
        ),
    )
    .unwrap();
    let mut flat = Dispatcher::http();
    assert!(flat.route(b"GET", b"/api/notes/:id", HandlerFn(reply)));
    assert!(flat.route(b"GET", b"/other/:id", HandlerFn(reply)));
    let app = Chain::new(
        Record {
            enter: "outer+",
            exit: "outer-",
            stop: false,
        },
        Fallback::new(group, flat),
    );
    let mut c = Recorder::default();
    let response = app
        .handle(&request("GET", "/api/notes/42?x=1"), &[], &mut c)
        .unwrap()
        .unwrap();
    assert_eq!(response.body, b"42");
    assert_eq!(
        c.events,
        ["outer+", "group+", "decline", "group-", "reply", "outer-"]
    );
    c.events.clear();
    assert_eq!(
        app.handle(&request("GET", "/other/7"), &[], &mut c)
            .unwrap()
            .unwrap()
            .body,
        b"7"
    );
    assert_eq!(c.events, ["outer+", "reply", "outer-"]);
    c.events.clear();
    assert!(app
        .handle(&request("GET", "/api/missing"), &[], &mut c)
        .unwrap()
        .is_none());
    assert_eq!(c.events, ["outer+", "group+", "group-", "outer-"]);
}

#[test]
fn mounted_method_errors_head_and_fallback_are_final() {
    let mut routes = Dispatcher::http();
    assert!(routes.route(b"GET", b"/notes/:id", HandlerFn(fail)));
    assert!(routes.route(b"HEAD", b"/notes/:id", HandlerFn(reply)));
    let group = Mount::new(
        b"/api",
        Chain::new(
            Record {
                enter: "group+",
                exit: "group-",
                stop: false,
            },
            routes,
        ),
    )
    .unwrap();
    let app = Fallback::new(group, HandlerFn(fail));
    let mut c = Recorder::default();
    let response = app
        .handle(&request("HEAD", "/api/notes/42"), &[], &mut c)
        .unwrap()
        .unwrap();
    assert_eq!(response.body, b"42");
    c.events.clear();
    let response = app
        .handle(&request("POST", "/api/notes/42"), &[], &mut c)
        .unwrap()
        .unwrap();
    assert_eq!(response.status, Status::MethodNotAllowed);
    assert_eq!(response.allow(), &[b"GET".to_vec(), b"HEAD".to_vec()]);
    assert_eq!(c.events, ["group+", "group-"]);
    c.events.clear();
    assert_eq!(
        app.handle(&request("GET", "/api/notes/42"), &[], &mut c),
        Err(())
    );
    assert_eq!(c.events, ["group+", "error", "group-"]);
}

#[test]
fn mounted_short_circuit_does_not_run_child_or_fallback() {
    let group = Mount::new(
        b"/api",
        Chain::new(
            Record {
                enter: "group+",
                exit: "group-",
                stop: true,
            },
            HandlerFn(fail),
        ),
    )
    .unwrap();
    let app = Fallback::new(group, HandlerFn(fail));
    let mut c = Recorder::default();
    assert_eq!(
        app.handle(&request("GET", "/api/item"), &[], &mut c)
            .unwrap()
            .unwrap()
            .status,
        Status::NotFound
    );
    assert_eq!(c.events, ["group+", "group-"]);
}

fn empty_query(r: &Request, p: &[Param], c: &mut Recorder) -> Result<Option<Response>, ()> {
    assert_eq!(request_query(r), Some(b"".as_slice()));
    reply(r, p, c)
}

#[test]
fn response_header_rejection_is_atomic() {
    let mut response = Response::text(Status::Ok, "ok");
    response.append_header(b"X-App", b"one").unwrap();
    assert!(response.append_header(b"Content-Length", b"99").is_err());
    assert!(response.append_header(b"X-App", b"bad\r\n").is_err());
    assert_eq!(response.headers().len(), 1);
    assert!(response
        .encode(false, false)
        .unwrap()
        .ends_with(b"X-App: one\r\n\r\nok"));
}

#[test]
fn query_access_preserves_order_empty_values_and_decode_once_with_caps() {
    let limits = QueryLimits {
        max_raw: 128,
        max_fields: 12,
        max_decoded: 64,
    };
    let r = request("GET", "/?q=one+two&q=%E2%98%83&bare&empty=&=x&&p=%2526");
    let raw = raw_query(&r, limits).unwrap();
    assert_eq!(raw[0].value, Some(b"one+two".as_slice()));
    assert_eq!(raw[2].value, None);
    assert_eq!(raw[3].value, Some(b"".as_slice()));
    assert_eq!(raw[5].name, b"");
    let decoded = decoded_query(&r, limits).unwrap();
    assert_eq!(decoded[0].value.as_deref(), Some("one two"));
    assert_eq!(decoded[1].value.as_deref(), Some("☃"));
    assert_eq!(decoded[6].value.as_deref(), Some("%26"));
    assert!(decoded_query(
        &request("GET", "/?"),
        QueryLimits {
            max_raw: 0,
            max_fields: 0,
            max_decoded: 0
        }
    )
    .unwrap()
    .is_empty());
    let exact = request("GET", "/?a=b");
    assert!(decoded_query(
        &exact,
        QueryLimits {
            max_raw: 3,
            max_fields: 1,
            max_decoded: 2
        }
    )
    .is_ok());
    for limits in [
        QueryLimits {
            max_raw: 2,
            ..limits
        },
        QueryLimits {
            max_fields: 0,
            ..limits
        },
        QueryLimits {
            max_decoded: 1,
            ..limits
        },
    ] {
        assert_eq!(decoded_query(&exact, limits), Err(QueryError::Limit));
    }
    assert_eq!(
        decoded_query(&request("GET", "/?q=%FF"), limits),
        Err(QueryError::InvalidUtf8)
    );
    for target in [b"/?q=%".as_slice(), b"/?q=%G0", b"/?q=%C0%AF"] {
        let mut r = request("GET", "/");
        r.target = target.to_vec();
        assert!(decoded_query(&r, limits).is_err());
    }
}

fn input_length(bytes: &[u8]) -> Result<usize, JsonBodyError> {
    Ok(bytes.len())
}
fn never_decode(_: &[u8]) -> Result<usize, JsonBodyError> {
    panic!("decoder must not run")
}
#[test]
fn json_body_checks_media_before_cap_before_single_decoder_call() {
    let mut r = request("POST", "/");
    r.body = b"{}".to_vec();
    assert_eq!(
        decode_json_body(&r, 0, never_decode),
        Err(JsonBodyError::UnsupportedMediaType)
    );
    r.headers.push((
        b"Content-Type".to_vec(),
        b"Application/JSON; charset=\"UTF-8\"".to_vec(),
    ));
    assert_eq!(
        decode_json_body(&r, 1, never_decode),
        Err(JsonBodyError::TooLarge)
    );
    assert_eq!(decode_json_body(&r, 2, input_length), Ok(2));
    r.headers
        .push((b"content-type".to_vec(), b"application/json".to_vec()));
    assert_eq!(
        decode_json_body(&r, 2, never_decode),
        Err(JsonBodyError::UnsupportedMediaType)
    );
    r.headers.pop();
    r.headers
        .push((b"Content-Encoding".to_vec(), b"gzip".to_vec()));
    assert_eq!(
        decode_json_body(&r, 2, never_decode),
        Err(JsonBodyError::UnsupportedMediaType)
    );
    assert_eq!(JsonBodyError::InvalidJson.status(), Status::BadRequest);
    assert_eq!(
        JsonBodyError::InvalidInput.status(),
        Status::UnprocessableContent
    );
}

#[test]
fn selected_pattern_tracks_terminal_dispatch_only() {
    let mut routes = Dispatcher::http();
    assert!(routes.route(b"GET", b"/notes/:first", HandlerFn(decline)));
    assert!(routes.route(b"GET", b"/notes/:id", HandlerFn(reply)));
    assert!(routes.route(b"POST", b"/notes/:write", HandlerFn(fail)));
    let app = Mount::new(b"/api", routes).unwrap();
    let mut context = Recorder::default();
    let mut pattern = Vec::new();
    for (method, expected) in [
        ("HEAD", "/api/notes/:id"),
        ("POST", "/api/notes/:write"),
        ("PUT", ""),
    ] {
        let result = app.handle_selected(
            &request(method, "/api/notes/7?secret"),
            &[],
            &mut context,
            Some(&mut pattern),
        );
        assert_eq!(pattern, expected.as_bytes());
        if method == "PUT" {
            assert_eq!(result.unwrap().unwrap().status, Status::MethodNotAllowed);
        } else if method == "POST" {
            assert!(result.is_err());
        }
    }
    assert_eq!(context.events, ["decline", "reply", "error"]);
}
