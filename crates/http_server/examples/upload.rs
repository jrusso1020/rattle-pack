//! Validate a tiny binary upload and return its size without storing client data.
use pack_http::{Request, Status};
use pack_http_server::multipart::{parse, Limits};
use pack_http_server::{
    ConnectionLimits, Dispatcher, HandlerFn, LoopbackServer, Param, Response, ServerLimits,
    Shutdown,
};
use std::time::Duration;

fn upload(request: &Request, _: &[Param], _: &mut ()) -> Result<Option<Response>, ()> {
    let limits = Limits {
        max_body: 1024,
        max_parts: 2,
        max_headers: 160,
        max_data: 512,
    };
    let response = match parse(request, limits) {
        Err(error) => Response::text(error.status(), "upload rejected"),
        Ok(parts) => {
            if parts.len() == 2
                && parts[0].name == "kind"
                && parts[0].filename.is_none()
                && parts[0].data == b"sample"
                && parts[1].name == "file"
                && parts[1].filename.is_some()
            {
                Response::text(Status::Ok, &format!("{} bytes", parts[1].data.len()))
            } else {
                Response::text(
                    Status::UnprocessableContent,
                    "expected kind=sample and file",
                )
            }
        }
    };
    Ok(Some(response))
}

fn routes() -> Dispatcher<HandlerFn<(), ()>> {
    let mut app = Dispatcher::http();
    assert!(app.route(b"POST", b"/upload", HandlerFn(upload)));
    app
}

fn main() {
    let limits = ServerLimits {
        connection: ConnectionLimits {
            max_body: 2048,
            ..ConnectionLimits::default()
        },
        max_connections: 1,
        ..ServerLimits::default()
    };
    let server = LoopbackServer::bind(0).unwrap();
    println!("Ready {}", server.local_addr().unwrap());
    server
        .serve_with_request_timeout(
            &routes(),
            &mut (),
            limits,
            &Shutdown::new(),
            Duration::from_secs(2),
        )
        .unwrap();
}
