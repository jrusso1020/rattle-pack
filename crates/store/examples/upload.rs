//! One synthetic slot. Run through scripts/store-upload.
use pack_http::{Request, Status};
use pack_http_server::multipart::{parse, Limits};
use pack_http_server::{
    ConnectionLimits, Dispatcher, HandlerFn, LoopbackServer, Param, Response, ServerLimits,
    Shutdown,
};
use pack_store::{Error, Key, Local};
use std::time::Duration;

fn upload(request: &Request, _: &[Param], store: &mut Local) -> Result<Option<Response>, ()> {
    let limits = Limits {
        max_body: 1024,
        max_parts: 1,
        max_headers: 160,
        max_data: 512,
    };
    Ok(Some(match parse(request, limits) {
        Err(error) => Response::text(error.status(), "upload rejected"),
        Ok(parts) if parts.len() == 1 && parts[0].name == "file" && parts[0].filename.is_some() => {
            match store.put(&Key::new("sample").unwrap(), parts[0].data) {
                Ok(()) => Response::text(Status::Created, "/sample"),
                Err(Error::TooLarge) => Response::text(Status::PayloadTooLarge, "too large"),
                Err(_) => Response::text(Status::InternalServerError, "storage unavailable"),
            }
        }
        Ok(_) => Response::text(Status::UnprocessableContent, "expected one file"),
    }))
}

fn download(_: &Request, _: &[Param], store: &mut Local) -> Result<Option<Response>, ()> {
    Ok(Some(match store.get(&Key::new("sample").unwrap()) {
        Ok(bytes) => Response::new(Status::Ok, bytes),
        Err(Error::NotFound) => Response::text(Status::NotFound, "missing"),
        Err(_) => Response::text(Status::InternalServerError, "storage unavailable"),
    }))
}

fn main() {
    let mut store = Local::open(&std::env::args().nth(1).expect("private directory"), 256).unwrap();
    let mut app = Dispatcher::http();
    assert!(app.route(b"POST", b"/sample", HandlerFn(upload)));
    assert!(app.route(b"GET", b"/sample", HandlerFn(download)));
    let limits = ServerLimits {
        connection: ConnectionLimits {
            max_body: 1024,
            ..ConnectionLimits::default()
        },
        max_connections: 1,
        ..ServerLimits::default()
    };
    let server = LoopbackServer::bind(0).unwrap();
    println!("Ready {}", server.local_addr().unwrap());
    server
        .serve_with_request_timeout(
            &app,
            &mut store,
            limits,
            &Shutdown::new(),
            Duration::from_secs(2),
        )
        .unwrap();
}
