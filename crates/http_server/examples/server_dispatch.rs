//! Deterministic composition and fallthrough with a synthetic recorder.
use pack_http::{Request, RequestParser, Status};
use pack_http_server::{Chain, Dispatcher, Handler, HandlerFn, Middleware, Param, Response};

struct Record;
impl Middleware<Vec<u8>, ()> for Record {
    fn handle(
        &self,
        r: &Request,
        p: &[Param],
        c: &mut Vec<u8>,
        next: &dyn Handler<Vec<u8>, ()>,
    ) -> Result<Option<Response>, ()> {
        c.push(1);
        let result = next.handle(r, p, c);
        c.push(4);
        result
    }
}
fn decline(_: &Request, _: &[Param], c: &mut Vec<u8>) -> Result<Option<Response>, ()> {
    c.push(2);
    Ok(None)
}
fn reply(_: &Request, _: &[Param], c: &mut Vec<u8>) -> Result<Option<Response>, ()> {
    c.push(3);
    Ok(Some(Response::new(Status::Ok, b"recorded".to_vec())))
}
fn main() {
    let mut mux = Dispatcher::new();
    assert!(mux.route(b"GET", b"/notes/:id", HandlerFn(decline)));
    assert!(mux.route(b"GET", b"/notes/:id", HandlerFn(reply)));
    let chain = Chain {
        middleware: Record,
        next: mux,
    };
    let request = RequestParser::new(8192, 256)
        .push(b"GET /notes/1 HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .unwrap()
        .1
        .unwrap();
    let mut recorder = Vec::new();
    let response = chain.handle(&request, &[], &mut recorder).unwrap().unwrap();
    assert_eq!(recorder, [1, 2, 3, 4]);
    assert_eq!(response.body, b"recorded");
    println!("Server dispatch: middleware order and route fallthrough passed.");
}
