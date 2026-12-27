use pack_http::{Request, RequestParser};
use pack_http_server::sse::{write, End, Error, Limits};
use pack_http_server::Shutdown;
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(3);
const HEAD:&[u8]=b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";

fn pair(method: &str) -> (TcpStream, TcpStream, Request, Limits) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (mut socket, _) = listener.accept().unwrap();
    let limits = Limits {
        deadline: Instant::now() + TIMEOUT,
        max_events: 2,
        max_event_bytes: 3,
    };
    client.set_read_timeout(Some(TIMEOUT)).unwrap();
    client.set_write_timeout(Some(TIMEOUT)).unwrap();
    socket.set_read_timeout(Some(TIMEOUT)).unwrap();
    let wire = format!("{method} /test HTTP/1.1\r\nHost: localhost\r\n\r\n");
    client.write_all(wire.as_bytes()).unwrap();
    let mut buf = vec![0; wire.len()];
    socket.read_exact(&mut buf).unwrap();
    let req = RequestParser::new(256, 0).push(&buf).unwrap().1.unwrap();
    (client, socket, req, limits)
}

fn received(mut client: TcpStream) -> Vec<u8> {
    let mut wire = Vec::new();
    client.read_to_end(&mut wire).unwrap();
    wire
}

#[test]
fn flushed_event_is_visible_before_cancellation_during_next_poll() {
    let (mut client, socket, req, limits) = pair("GET");
    let stop = Shutdown::new();
    let worker_stop = stop.clone();
    let (tx, rx) = mpsc::channel();
    let (waiting, entered) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        let mut n = 0;
        write(socket, &req, limits, &worker_stop, |control| {
            n += 1;
            if n == 1 {
                return Ok(Some("one".into()));
            }
            let budget = control.remaining().unwrap();
            waiting.send(()).unwrap();
            rx.recv_timeout(budget).unwrap();
            assert!(matches!(control.remaining(), Err(Error::Cancelled)));
            Ok(Some("two".into()))
        })
    });
    entered.recv_timeout(TIMEOUT).unwrap();
    let expected = [HEAD, b"b\r\ndata: one\n\n\r\n"].concat();
    let mut wire = vec![0; expected.len()];
    client.read_exact(&mut wire).unwrap();
    assert_eq!(wire, expected);
    stop.request();
    tx.send(()).unwrap();
    assert!(matches!(worker.join().unwrap(), Err(Error::Cancelled)));
    assert!(received(client).is_empty());
}

#[test]
fn head_never_polls_and_clean_get_terminates() {
    for method in ["GET", "HEAD"] {
        let (client, socket, req, limits) = pair(method);
        let mut data = Some("é".to_string());
        let end = write(socket, &req, limits, &Shutdown::new(), |_| {
            assert_eq!(method, "GET");
            Ok(data.take())
        })
        .unwrap();
        assert_eq!(end, End::Complete);
        let body = if method == "GET" {
            "a\r\ndata: é\n\n\r\n0\r\n\r\n"
        } else {
            ""
        };
        assert_eq!(received(client), [HEAD, body.as_bytes()].concat());
    }
}

#[test]
fn event_limit_finishes_without_extra_poll() {
    let (client, socket, req, limits) = pair("GET");
    let mut polls = 0;
    let end = write(socket, &req, limits, &Shutdown::new(), |_| {
        polls += 1;
        Ok(Some("abc".into()))
    })
    .unwrap();
    assert_eq!(polls, 2);
    assert_eq!(end, End::EventLimit);
    assert_eq!(
        received(client),
        [
            HEAD,
            b"b\r\ndata: abc\n\n\r\nb\r\ndata: abc\n\n\r\n0\r\n\r\n"
        ]
        .concat()
    );
}

#[test]
fn failed_event_never_writes_data_or_success_terminator() {
    for item in ["éé", "\n", "\r", "err"] {
        let (client, socket, req, limits) = pair("GET");
        let error = write(socket, &req, limits, &Shutdown::new(), |_| {
            if item == "err" {
                return Err(io::ErrorKind::InvalidData.into());
            }
            Ok(Some(item.into()))
        })
        .unwrap_err();
        match item {
            "éé" => assert!(matches!(error, Error::TooLarge)),
            "err" => assert!(matches!(error, Error::Producer(_))),
            _ => assert!(matches!(error, Error::InvalidData)),
        }
        assert_eq!(received(client), HEAD);
    }
}

#[test]
fn reject_before_commit() {
    for mode in ["cancel", "expired", "method", "count", "size"] {
        let (client, socket, req, mut limits) = pair(if mode == "method" { "POST" } else { "GET" });
        let stop = Shutdown::new();
        match mode {
            "cancel" => stop.request(),
            "expired" => limits.deadline = Instant::now(),
            "count" => limits.max_events = 0,
            "size" => limits.max_event_bytes = 65537,
            _ => {}
        }
        let error = write(socket, &req, limits, &stop, |_| panic!("unexpected poll")).unwrap_err();
        match mode {
            "cancel" => assert!(matches!(error, Error::Cancelled)),
            "expired" => assert!(matches!(error, Error::Expired)),
            _ => assert!(matches!(error, Error::InvalidInput)),
        }
        assert!(received(client).is_empty());
    }
}

#[test]
fn production_counts_against_the_original_deadline() {
    let (client, socket, req, mut limits) = pair("GET");
    limits.deadline = Instant::now() + Duration::from_millis(100);
    let error = write(socket, &req, limits, &Shutdown::new(), |control| {
        std::thread::sleep(control.remaining().unwrap() + Duration::from_millis(5));
        Ok(Some("old".into()))
    })
    .unwrap_err();
    assert!(matches!(error, Error::Expired));
    assert_eq!(received(client), HEAD);
}
