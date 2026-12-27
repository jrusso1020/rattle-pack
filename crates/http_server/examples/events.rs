//! Dedicated public loopback demo. No protected routes or private data.
use pack_http::{RequestParser, Status};
use pack_http_server::sse::{write, Limits};
use pack_http_server::{Response, Shutdown};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

fn main() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    println!("Ready {}", listener.local_addr().unwrap());
    let (mut socket, _) = listener.accept().unwrap();
    drop(listener);
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut parser = RequestParser::new(2048, 0);
    let mut buf = [0; 2048];
    // Serve only the first request. The writer closes this connection.
    let request = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || socket.set_read_timeout(Some(left)).is_err() {
            return;
        }
        let n = match socket.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        match parser.push(&buf[..n]) {
            Ok((_, Some(request))) => break request,
            Ok((_, None)) => continue,
            Err(_) => return,
        }
    };
    if request.target != b"/events" || (request.method != b"GET" && request.method != b"HEAD") {
        let left = deadline.saturating_duration_since(Instant::now());
        if !left.is_zero() && socket.set_write_timeout(Some(left)).is_ok() {
            let miss = Response::new(Status::NotFound, Vec::new());
            let _ = socket.write_all(&miss.encode(true, request.method == b"HEAD").unwrap());
        }
        return;
    }

    let limits = Limits {
        deadline,
        max_events: 3,
        max_event_bytes: 32,
    };
    let mut progress = 0;
    let result = write(socket, &request, limits, &Shutdown::new(), |control| {
        if progress > 0 {
            let Ok(left) = control.remaining() else {
                return Ok(None);
            };
            std::thread::sleep(left.min(Duration::from_millis(250)));
        }
        let event = format!("progress={progress}");
        progress += 50;
        Ok(Some(event))
    });
    println!("{result:?}");
}
