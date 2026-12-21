//! Small-app quickstart: only loopback, no database or framework dependencies.
use pack_http::{Request, Status};
use pack_http_server::{
    body_text, param_text, request_query, Chain, Dispatcher, Fallback, Handler, HandlerFn,
    LoopbackServer, MiddlewareFn, Mount, Param, Recover, Response, ServerLimits, Shutdown,
};

struct App {
    shutdown: Shutdown,
    entered: usize,
    exited: usize,
    errors: usize,
    group_entered: usize,
    group_exited: usize,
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
    let result = next.handle(request, params, app);
    app.exited += 1;
    result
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
    Response::text(Status::InternalServerError, "application error")
}
fn stop(_: &Request, _: &[Param], app: &mut App) -> Result<Option<Response>, AppError> {
    app.shutdown.request();
    Ok(Some(Response::text(Status::Ok, "stopping")))
}
fn main() {
    let port = std::env::args()
        .nth(1)
        .map(|s| s.parse::<u16>().expect("port must fit u16"))
        .unwrap_or(0);
    let mut routes = Dispatcher::http();
    assert!(routes.route(b"GET", b"/health", HandlerFn(health)));
    assert!(routes.route(b"GET", b"/hello/:name", HandlerFn(hello)));
    assert!(routes.route(b"POST", b"/echo", HandlerFn(echo)));
    assert!(routes.route(b"GET", b"/error", HandlerFn(sample_error)));
    assert!(routes.route(b"POST", b"/stop", HandlerFn(stop)));
    let mut api = Dispatcher::http();
    assert!(api.route(b"GET", b"/", HandlerFn(health)));
    assert!(api.route(b"GET", b"/hello/:name", HandlerFn(hello)));
    assert!(api.route(b"POST", b"/echo", HandlerFn(echo)));
    assert!(api.route(b"GET", b"/query", HandlerFn(query)));
    let group = Mount::new(b"/api/v1", Chain::new(MiddlewareFn(group_audit), api)).unwrap();
    let handler = Recover::new(
        Chain::new(MiddlewareFn(audit), Fallback::new(group, routes)),
        recover,
    );
    let shutdown = Shutdown::new();
    let mut app = App {
        shutdown: shutdown.clone(),
        entered: 0,
        exited: 0,
        errors: 0,
        group_entered: 0,
        group_exited: 0,
    };
    let server = LoopbackServer::bind(port).unwrap();
    println!("Ready {}", server.local_addr().unwrap());
    let report = server
        .serve(&handler, &mut app, ServerLimits::default(), &shutdown)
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
