//! Exercise an opaque credential without printing it or opening a socket.
use pack_http::{RequestParser, Status};
use pack_http_server::auth::sessions::{unix_seconds, Error, Sessions};
use pack_http_server::auth::Protected;
use pack_http_server::{Dispatcher, Handler, Response};

fn main() {
    let mut store = Sessions::new(2);
    if std::env::args().nth(1).as_deref() == Some("--expect-outage") {
        assert_eq!(store.issue(7u32, 300).err(), Some(Error::Crypto));
        assert_eq!(store.revoke(&[b'a'; 64]), Err(Error::Crypto));
        assert!(Sessions::verify(&[b'a'; 64], &store).is_none());
        println!("OpenSSL provider unavailable. Issuance, revocation and lookup failed closed.");
        return;
    }
    let token = store.issue(7u32, 300).unwrap();
    let guard = Protected {
        verify: Sessions::verify,
        now: unix_seconds,
        permit: |id, _, _| *id == 7,
        endpoint: |_, _, _| Response::text(Status::Ok, "private report"),
    };
    let mut routes = Dispatcher::http();
    assert!(routes.route(b"GET", b"/report", guard));
    let get = |credential: &[u8], store: &mut Sessions<u32>| {
        let mut wire = b"GET /report HTTP/1.1\r\nHost: local\r\nAuthorization: Bearer ".to_vec();
        wire.extend_from_slice(credential);
        wire.extend_from_slice(b"\r\n\r\n");
        let request = RequestParser::new(512, 0).push(&wire).unwrap().1.unwrap();
        let result: Result<_, ()> = routes.handle(&request, &[], store);
        result.unwrap().unwrap().status
    };
    assert_eq!(get(token.as_bytes(), &mut store), Status::Ok);
    let mut forged = token.as_bytes().to_vec();
    forged[0] = if forged[0] == b'a' { b'b' } else { b'a' };
    assert_eq!(get(&forged, &mut store), Status::Unauthorized);
    // Keep both entries in the store so expiry cannot pass via eviction.
    let short = store.issue(7u32, 1).unwrap();
    std::thread::sleep(std::time::Duration::from_secs(1));
    assert!(Sessions::verify(short.as_bytes(), &store).is_none());
    assert_eq!(get(short.as_bytes(), &mut store), Status::Unauthorized);
    assert_eq!(get(token.as_bytes(), &mut store), Status::Ok);
    assert!(store.revoke(token.as_bytes()).unwrap());
    assert_eq!(get(token.as_bytes(), &mut store), Status::Unauthorized);
    println!(
        "Accepted the issued credential and rejected forgery, expiry and replay after revocation."
    );
}
