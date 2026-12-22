//! Disposable, DB-free loopback service. Run scripts/test-http-serving.py against it.
use pack_http::{Request, Status};
use pack_http_server::{
    ConnectionLimits, Dispatcher, HandlerFn, LoopbackServer, Param, Response, ServerLimits,
    Shutdown,
};
use std::time::Duration;

fn hello(_: &Request, _: &[Param], _: &mut Shutdown) -> Result<Option<Response>, ()> {
    Ok(Some(Response::new(Status::Ok, b"hello".to_vec())))
}
fn echo(request: &Request, _: &[Param], _: &mut Shutdown) -> Result<Option<Response>, ()> {
    Ok(Some(Response::new(Status::Ok, request.body.clone())))
}
fn stop(_: &Request, _: &[Param], shutdown: &mut Shutdown) -> Result<Option<Response>, ()> {
    shutdown.request();
    Ok(Some(Response::new(Status::Ok, b"stopping".to_vec())))
}
fn main() {
    let mode = std::env::args().nth(1);
    let budget = mode.as_deref() == Some("budget");
    let deadline = mode.as_deref() == Some("deadline");
    let mut mux = Dispatcher::new();
    assert!(mux.route(b"GET", b"/hello", HandlerFn(hello)));
    assert!(mux.route(b"POST", b"/echo", HandlerFn(echo)));
    assert!(mux.route(b"GET", b"/stop", HandlerFn(stop)));
    let shutdown = Shutdown::new();
    let mut context = shutdown.clone();
    let limits = ServerLimits {
        connection: ConnectionLimits {
            max_head: 128,
            max_body: 8,
            max_response_body: 16,
            max_requests: 2,
        },
        max_connections: if budget { 1 } else { 5 },
        io_timeout: Duration::from_secs(if deadline { 10 } else { 1 }),
        accept_poll: Duration::from_millis(5),
    };
    let server = LoopbackServer::bind(0).unwrap();
    println!("Ready {}", server.local_addr().unwrap());
    if deadline {
        let result = server.serve_with_request_timeout(
            &mux,
            &mut context,
            limits,
            &shutdown,
            Duration::from_millis(400),
        );
        assert!(
            matches!(result, Err(pack_http_server::ServeError::Io(error))
            if error.kind() == std::io::ErrorKind::TimedOut)
        );
        println!("Request timed out");
        return;
    }
    let result = server.serve(&mux, &mut context, limits, &shutdown).unwrap();
    println!(
        "Stopped {:?} connections={} requests={}",
        result.end, result.connections, result.requests
    );
}
