use pack_db::{embed, EmbedValue, Jsonb};
use pack_log::{Field, Format, Level, Logger};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, Instant};
// Small-app quickstart: loopback only; existing JSON/logging libraries, no database connection.
use pack_http::{Request, Status};
use pack_http_server::{
    body_text, param_text, request_path, request_query, Chain, Dispatcher, Fallback, Handler,
    HandlerFn, LoopbackServer, MiddlewareFn, Mount, Param, Recover, Response, ServerLimits,
    Shutdown,
};

struct App {
    shutdown: Shutdown,
    entered: usize,
    exited: usize,
    errors: usize,
    group_entered: usize,
    group_exited: usize,
    ids: Arc<AtomicUsize>,
    logs: Arc<Mutex<Vec<u8>>>,
    log_losses: Arc<AtomicUsize>,
    current_id: usize,
    origin: Instant,
}
#[derive(Debug)]
enum AppError {
    Sample,
}

fn audit(
    request: &Request,
    params: &[Param],
    app: &mut App,
    next: &dyn Handler<App, AppError>,
) -> Result<Option<Response>, AppError> {
    app.entered += 1;
    let id = app.ids.fetch_add(1, Ordering::SeqCst) + 1;
    app.current_id = id;
    let result = match next.handle(request, params, app) {
        Ok(response) => {
            let mut response =
                response.unwrap_or_else(|| Response::new(Status::NotFound, Vec::new()));
            match response.append_header(b"X-Request-Id", id.to_string().as_bytes()) {
                Ok(()) => Ok(Some(response)),
                Err(_) => Err(AppError::Sample),
            }
        }
        Err(error) => Err(error),
    };
    app.exited += 1;
    let mut record = Vec::new();
    let fields = [
        Field::Uint("request_id", id as u64),
        Field::Bool("failed", result.is_err()),
    ];
    let log = Logger::new(Level::Info, Format::Json, "http");
    let rendered = log
        .log(
            &mut record,
            Level::Info,
            app.origin.elapsed().as_micros() as u64,
            "handler returned",
            &fields,
        )
        .is_ok();
    let mut saved = false;
    if rendered {
        if let Ok(mut sink) = app.logs.lock() {
            if sink.len() + record.len() <= 8192 {
                sink.extend_from_slice(&record);
                saved = true;
            }
        }
    }
    if !saved {
        app.log_losses.fetch_add(1, Ordering::SeqCst);
    }
    result
}
fn denied_origin() -> Response {
    let mut response = Response::text(Status::Forbidden, "origin denied");
    response
        .append_header(
            b"Vary",
            b"Origin, Access-Control-Request-Method, Access-Control-Request-Headers",
        )
        .unwrap();
    response
}

// Illustrative policy only: fixed synthetic token, no credentials in logs.
fn header_policy(
    request: &Request,
    params: &[Param],
    app: &mut App,
    next: &dyn Handler<App, AppError>,
) -> Result<Option<Response>, AppError> {
    let origins = request.header_values(b"origin");
    if origins.len() > 1 || (!origins.is_empty() && origins[0] != b"https://client.example") {
        return Ok(Some(denied_origin()));
    }
    let private = request_path(request) == b"/private";
    let mut response = if private && request.method == b"OPTIONS" {
        let methods = request.header_values(b"access-control-request-method");
        let fields = request.header_values(b"access-control-request-headers");
        if origins.len() != 1
            || methods != vec![b"GET".as_slice()]
            || (fields.len() > 1
                || (!fields.is_empty() && !fields[0].eq_ignore_ascii_case(b"authorization")))
        {
            return Ok(Some(denied_origin()));
        }
        let mut response = Response::text(Status::Ok, "");
        response
            .append_header(b"Access-Control-Allow-Methods", b"GET")
            .unwrap();
        response
            .append_header(b"Access-Control-Allow-Headers", b"Authorization")
            .unwrap();
        Some(response)
    } else if private
        && request.header_values(b"authorization") != vec![b"Bearer synthetic-demo".as_slice()]
    {
        let mut response = Response::text(Status::Unauthorized, "authorization required");
        response
            .append_header(b"WWW-Authenticate", b"Bearer")
            .unwrap();
        Some(response)
    } else {
        next.handle(request, params, app)?
    };
    if let Some(ref mut response) = response {
        response
            .append_header(
                b"Vary",
                b"Origin, Access-Control-Request-Method, Access-Control-Request-Headers",
            )
            .unwrap();
        if private {
            response
                .append_header(b"Cache-Control", b"no-store")
                .unwrap();
        }
        if !origins.is_empty() {
            response
                .append_header(b"Access-Control-Allow-Origin", b"https://client.example")
                .unwrap();
        }
    }
    Ok(response)
}
fn group_audit(
    request: &Request,
    params: &[Param],
    app: &mut App,
    next: &dyn Handler<App, AppError>,
) -> Result<Option<Response>, AppError> {
    app.group_entered += 1;
    let result = next.handle(request, params, app);
    app.group_exited += 1;
    result
}
fn query(request: &Request, _: &[Param], _: &mut App) -> Result<Option<Response>, AppError> {
    let raw = request_query(request).unwrap_or(b"");
    Ok(Some(Response::new(Status::Ok, raw.to_vec())))
}
embed! { struct CountInput { count: i64 } }
fn count_input(body: &[u8]) -> Result<CountInput, pack_http_server::JsonBodyError> {
    use pack_http_server::JsonBodyError;
    let json = Jsonb::parse(body).map_err(|_| JsonBodyError::InvalidJson)?;
    // Like Dispatch's scalar move schema: one numeric member cannot contain a comma.
    // Reject multi-member/duplicate input before typed validation; no second parser.
    if body.contains(&b',') {
        return Err(JsonBodyError::InvalidInput);
    }
    let input = CountInput::from_json(&json).map_err(|_| JsonBodyError::InvalidInput)?;
    if input.count < 1 || input.count > 100 {
        return Err(JsonBodyError::InvalidInput);
    }
    Ok(input)
}
fn count(request: &Request, _: &[Param], _: &mut App) -> Result<Option<Response>, AppError> {
    let response = match pack_http_server::decode_json_body(request, 128, count_input) {
        Ok(input) => Response::json(
            Status::Ok,
            format!("{{\"count\":{}}}", input.count).into_bytes(),
        ),
        Err(error) => Response::text(error.status(), "invalid JSON input"),
    };
    Ok(Some(response))
}
fn search(request: &Request, _: &[Param], _: &mut App) -> Result<Option<Response>, AppError> {
    use pack_http_server::{decoded_query, QueryLimits};
    let limits = QueryLimits {
        max_raw: 128,
        max_fields: 8,
        max_decoded: 96,
    };
    let fields = match decoded_query(request, limits) {
        Ok(fields) => fields,
        Err(_) => return Ok(Some(Response::text(Status::BadRequest, "invalid query"))),
    };
    let mut output = String::new();
    let mut found = false;
    for field in fields {
        if field.name == "q" {
            if found {
                output.push('|');
            }
            found = true;
            output.push_str(field.value.as_deref().unwrap_or("<missing>"));
        }
    }
    Ok(Some(Response::text(Status::Ok, &output)))
}
fn health(_: &Request, _: &[Param], _: &mut App) -> Result<Option<Response>, AppError> {
    Ok(Some(Response::json(Status::Ok, b"{\"ok\":true}".to_vec())))
}
fn hello(_: &Request, params: &[Param], _: &mut App) -> Result<Option<Response>, AppError> {
    let name = match param_text(params, b"name") {
        Some(name) if name.len() <= 32 => name,
        _ => {
            return Ok(Some(Response::text(
                Status::BadRequest,
                "name must fit 32 UTF-8 bytes",
            )))
        }
    };
    Ok(Some(Response::text(Status::Ok, &format!("Hello, {name}!"))))
}
fn echo(request: &Request, _: &[Param], _: &mut App) -> Result<Option<Response>, AppError> {
    Ok(Some(match body_text(request) {
        Some(body) => Response::text(Status::Ok, body),
        None => Response::text(Status::BadRequest, "body must be UTF-8"),
    }))
}
fn sample_error(_: &Request, _: &[Param], _: &mut App) -> Result<Option<Response>, AppError> {
    Err(AppError::Sample)
}
fn recover(_: AppError, _: &Request, app: &mut App) -> Response {
    app.errors += 1;
    let mut response = Response::text(Status::InternalServerError, "application error");
    response
        .append_header(b"X-Request-Id", app.current_id.to_string().as_bytes())
        .unwrap();
    response
}
fn stop(_: &Request, _: &[Param], app: &mut App) -> Result<Option<Response>, AppError> {
    app.shutdown.request();
    Ok(Some(Response::text(Status::Ok, "stopping")))
}
fn build_handler() -> impl Handler<App, AppError> + Send {
    let mut routes = Dispatcher::http();
    assert!(routes.route(b"GET", b"/health", HandlerFn(health)));
    assert!(routes.route(b"GET", b"/hello/:name", HandlerFn(hello)));
    assert!(routes.route(b"POST", b"/echo", HandlerFn(echo)));
    assert!(routes.route(b"GET", b"/error", HandlerFn(sample_error)));
    assert!(routes.route(b"POST", b"/stop", HandlerFn(stop)));
    assert!(routes.route(b"GET", b"/private", HandlerFn(health)));
    assert!(routes.route(b"GET", b"/search", HandlerFn(search)));
    assert!(routes.route(b"POST", b"/count", HandlerFn(count)));
    let mut api = Dispatcher::http();
    assert!(api.route(b"GET", b"/", HandlerFn(health)));
    assert!(api.route(b"GET", b"/hello/:name", HandlerFn(hello)));
    assert!(api.route(b"POST", b"/echo", HandlerFn(echo)));
    assert!(api.route(b"GET", b"/query", HandlerFn(query)));
    let group = Mount::new(b"/api/v1", Chain::new(MiddlewareFn(group_audit), api)).unwrap();
    Recover::new(
        Chain::new(
            MiddlewareFn(audit),
            Chain::new(MiddlewareFn(header_policy), Fallback::new(group, routes)),
        ),
        recover,
    )
}

fn main() {
    let argument = std::env::args().nth(1);
    let concurrent = argument.as_deref() == Some("concurrent");
    let port = if concurrent {
        0
    } else {
        argument
            .map(|s| s.parse::<u16>().expect("port must fit u16"))
            .unwrap_or(0)
    };
    let shutdown = Shutdown::new();
    let ids = Arc::new(AtomicUsize::new(0));
    let logs = Arc::new(Mutex::new(Vec::new()));
    let losses = Arc::new(AtomicUsize::new(0));
    let origin = Instant::now();
    let mut app = App {
        shutdown: shutdown.clone(),
        entered: 0,
        exited: 0,
        errors: 0,
        group_entered: 0,
        group_exited: 0,
        ids: ids.clone(),
        logs: logs.clone(),
        log_losses: losses.clone(),
        current_id: 0,
        origin,
    };
    let server = LoopbackServer::bind(port).unwrap();
    println!("Ready {}", server.local_addr().unwrap());
    if concurrent {
        let mut workers = Vec::new();
        for _ in 0..2 {
            workers.push((
                build_handler(),
                App {
                    shutdown: shutdown.clone(),
                    entered: 0,
                    exited: 0,
                    errors: 0,
                    group_entered: 0,
                    group_exited: 0,
                    ids: ids.clone(),
                    logs: logs.clone(),
                    log_losses: losses.clone(),
                    current_id: 0,
                    origin,
                },
            ));
        }
        let report = server
            .serve_concurrent(
                workers,
                ServerLimits::default(),
                &shutdown,
                Duration::from_secs(2),
            )
            .unwrap();
        println!(
            "Stopped Concurrent {:?} connections={} requests={} io_failures={}",
            report.end, report.connections, report.requests, report.io_failures
        );
    } else {
        let report = server
            .serve_with_request_timeout(
                &build_handler(),
                &mut app,
                ServerLimits::default(),
                &shutdown,
                Duration::from_secs(2),
            )
            .unwrap();
        println!(
            "Stopped {:?} connections={} requests={} middleware={}/{} errors={} group={}/{}",
            report.end,
            report.connections,
            report.requests,
            app.entered,
            app.exited,
            app.errors,
            app.group_entered,
            app.group_exited
        );
    }
    let bytes = logs.lock().unwrap();
    print!("{}", std::str::from_utf8(&bytes).unwrap());
    println!("Logs dropped={}", losses.load(Ordering::SeqCst));
}
