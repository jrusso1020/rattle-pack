use super::*;
use crate::{HandlerFn, Param};
use pack_http::Request;

struct Wire {
    input: Vec<u8>,
    at: usize,
    output: Vec<u8>,
    reads: usize,
    chunk: usize,
    read_fault: Option<ErrorKind>,
    write_fault: Option<ErrorKind>,
    write_zero: bool,
    flush_fault: Option<ErrorKind>,
    flushes: usize,
    stop_on_read: Option<Shutdown>,
}
impl Wire {
    fn new(input: Vec<u8>) -> Self {
        Self {
            input,
            at: 0,
            output: Vec::new(),
            reads: 0,
            chunk: 4096,
            read_fault: None,
            write_fault: None,
            write_zero: false,
            flush_fault: None,
            flushes: 0,
            stop_on_read: None,
        }
    }
}
impl Read for Wire {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.reads += 1;
        if let Some(fault) = self.read_fault.take() {
            return Err(fault.into());
        }
        let n = (self.input.len() - self.at).min(buf.len()).min(self.chunk);
        buf[..n].copy_from_slice(&self.input[self.at..self.at + n]);
        self.at += n;
        if let Some(stop) = self.stop_on_read.take() {
            stop.request();
        }
        Ok(n)
    }
}
impl Write for Wire {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if let Some(fault) = self.write_fault.take() {
            return Err(fault.into());
        }
        if self.write_zero {
            return Ok(0);
        }
        let n = buf.len().min(self.chunk);
        self.output.extend_from_slice(&buf[..n]);
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.flushes += 1;
        if let Some(fault) = self.flush_fault.take() {
            return Err(fault.into());
        }
        Ok(())
    }
}

#[derive(Default)]
struct Context {
    calls: usize,
    fail: bool,
    stop: Option<Shutdown>,
}
fn sample(
    request: &Request,
    _: &[Param],
    c: &mut Context,
) -> Result<Option<Response>, &'static str> {
    c.calls += 1;
    if c.fail {
        return Err("synthetic app error");
    }
    if let Some(stop) = &c.stop {
        stop.request();
    }
    if request.target == b"/missing" {
        return Ok(None);
    }
    let body = if request.method == b"POST" {
        request.body.clone()
    } else {
        b"hello".to_vec()
    };
    Ok(Some(Response::new(Status::Ok, body)))
}
fn get(method: &str, path: &str, close: bool) -> Vec<u8> {
    format!(
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\n{}\r\n",
        if close { "Connection: close\r\n" } else { "" }
    )
    .into_bytes()
}
fn post(body: &[u8]) -> Vec<u8> {
    let mut result = format!(
        "POST /echo HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    result.extend_from_slice(body);
    result
}
fn run(
    wire: &mut Wire,
    context: &mut Context,
    limits: ConnectionLimits,
    stop: &Shutdown,
) -> Result<ConnectionReport, ServeError<&'static str>> {
    serve_connection(wire, &HandlerFn(sample), context, limits, stop)
}

#[test]
fn pipeline_head_and_request_budget() {
    let mut input = get("HEAD", "/hello", false);
    input.extend(get("GET", "/hello", false));
    input.extend(get("GET", "/hello", false));
    let mut wire = Wire::new(input);
    let mut c = Context::default();
    let limits = ConnectionLimits {
        max_requests: 2,
        ..ConnectionLimits::default()
    };
    assert_eq!(
        run(&mut wire, &mut c, limits, &Shutdown::new()).unwrap(),
        report(2, ConnectionEnd::RequestBudget)
    );
    assert_eq!(c.calls, 2);
    assert_eq!(wire.flushes, 2);
    let mut expected = encode_response(Status::Ok, b"hello", false, true);
    expected.extend(encode_response(Status::Ok, b"hello", true, false));
    assert_eq!(wire.output, expected);
}

#[test]
fn short_interrupted_io_and_explicit_close() {
    let mut wire = Wire::new(get("GET", "/hello", true));
    wire.chunk = 1;
    wire.read_fault = Some(ErrorKind::Interrupted);
    wire.write_fault = Some(ErrorKind::Interrupted);
    let result = run(
        &mut wire,
        &mut Context::default(),
        ConnectionLimits::default(),
        &Shutdown::new(),
    )
    .unwrap();
    assert_eq!(result, report(1, ConnectionEnd::RequestedClose));
    assert_eq!(
        wire.output,
        encode_response(Status::Ok, b"hello", true, false)
    );
}

#[test]
fn request_body_and_head_boundaries() {
    let limits = ConnectionLimits {
        max_body: 4,
        ..ConnectionLimits::default()
    };
    let mut c = Context::default();
    let mut accepted = Wire::new(post(b"four"));
    assert_eq!(
        run(&mut accepted, &mut c, limits, &Shutdown::new())
            .unwrap()
            .requests,
        1
    );
    assert_eq!(
        accepted.output,
        encode_response(Status::Ok, b"four", true, false)
    );
    let mut over = Wire::new(post(b"fives"));
    assert_eq!(
        run(&mut over, &mut c, limits, &Shutdown::new()).unwrap(),
        report(0, ConnectionEnd::Rejected(ParseError::BodyTooLarge))
    );
    assert_eq!(
        over.output,
        encode_response(Status::PayloadTooLarge, b"", true, false)
    );
    assert_eq!(c.calls, 1);
    let bytes = get("GET", "/hello", true);
    let exact = ConnectionLimits {
        max_head: bytes.len(),
        ..limits
    };
    assert_eq!(
        run(
            &mut Wire::new(bytes.clone()),
            &mut c,
            exact,
            &Shutdown::new()
        )
        .unwrap()
        .requests,
        1
    );
    let small = ConnectionLimits {
        max_head: bytes.len() - 1,
        ..limits
    };
    assert_eq!(
        run(&mut Wire::new(bytes), &mut c, small, &Shutdown::new())
            .unwrap()
            .end,
        ConnectionEnd::Rejected(ParseError::HeaderTooLarge)
    );
}

#[test]
fn eof_fallback_and_invalid_limits() {
    let mut wire = Wire::new(get("GET", "/missing", false));
    assert_eq!(
        run(
            &mut wire,
            &mut Context::default(),
            ConnectionLimits::default(),
            &Shutdown::new()
        )
        .unwrap(),
        report(1, ConnectionEnd::Eof)
    );
    assert_eq!(
        wire.output,
        encode_response(Status::NotFound, b"", false, false)
    );
    for limits in [
        ConnectionLimits {
            max_requests: 0,
            ..ConnectionLimits::default()
        },
        ConnectionLimits {
            max_head: 0,
            ..ConnectionLimits::default()
        },
    ] {
        let mut wire = Wire::new(Vec::new());
        assert!(matches!(
            run(&mut wire, &mut Context::default(), limits, &Shutdown::new()),
            Err(ServeError::InvalidLimits)
        ));
        assert_eq!(wire.reads, 0);
    }
    let zero = ConnectionLimits {
        max_body: 0,
        max_response_body: 0,
        ..ConnectionLimits::default()
    };
    assert!(run(
        &mut Wire::new(get("GET", "/missing", true)),
        &mut Context::default(),
        zero,
        &Shutdown::new()
    )
    .is_ok());
}

#[test]
fn cancellation_before_read_after_read_and_during_handler() {
    let stop = Shutdown::new();
    stop.request();
    let mut wire = Wire::new(get("GET", "/hello", false));
    assert_eq!(
        run(
            &mut wire,
            &mut Context::default(),
            ConnectionLimits::default(),
            &stop
        )
        .unwrap(),
        report(0, ConnectionEnd::Shutdown)
    );
    assert_eq!(wire.reads, 0);
    let stop = Shutdown::new();
    let mut wire = Wire::new(get("GET", "/hello", false));
    wire.stop_on_read = Some(stop.clone());
    let mut c = Context::default();
    assert_eq!(
        run(&mut wire, &mut c, ConnectionLimits::default(), &stop)
            .unwrap()
            .end,
        ConnectionEnd::Shutdown
    );
    assert_eq!(c.calls, 0);
    let stop = Shutdown::new();
    let mut input = get("GET", "/hello", false);
    input.extend(get("GET", "/hello", false));
    let mut wire = Wire::new(input);
    let mut c = Context {
        stop: Some(stop.clone()),
        ..Context::default()
    };
    assert_eq!(
        run(&mut wire, &mut c, ConnectionLimits::default(), &stop).unwrap(),
        report(1, ConnectionEnd::Shutdown)
    );
    assert_eq!(c.calls, 1);
    assert_eq!(
        wire.output,
        encode_response(Status::Ok, b"hello", true, false)
    );
}

#[test]
fn application_and_io_errors_propagate_without_retry() {
    let mut wire = Wire::new(get("GET", "/hello", false));
    let mut c = Context {
        fail: true,
        ..Context::default()
    };
    assert!(matches!(
        run(
            &mut wire,
            &mut c,
            ConnectionLimits::default(),
            &Shutdown::new()
        ),
        Err(ServeError::Handler("synthetic app error"))
    ));
    assert_eq!(c.calls, 1);
    assert!(wire.output.is_empty());
    let mut wire = Wire::new(Vec::new());
    wire.read_fault = Some(ErrorKind::TimedOut);
    assert!(
        matches!(run(&mut wire, &mut Context::default(), ConnectionLimits::default(), &Shutdown::new()), Err(ServeError::Io(e)) if e.kind() == ErrorKind::TimedOut)
    );
    let mut wire = Wire::new(get("GET", "/hello", true));
    wire.write_zero = true;
    let mut c = Context::default();
    assert!(
        matches!(run(&mut wire, &mut c, ConnectionLimits::default(), &Shutdown::new()), Err(ServeError::Io(e)) if e.kind() == ErrorKind::WriteZero)
    );
    assert_eq!(c.calls, 1);
}

#[test]
fn oversized_response_fails_before_writing_even_for_head() {
    let mut wire = Wire::new(get("HEAD", "/hello", true));
    let limits = ConnectionLimits {
        max_response_body: 4,
        ..ConnectionLimits::default()
    };
    assert!(matches!(
        run(&mut wire, &mut Context::default(), limits, &Shutdown::new()),
        Err(ServeError::ResponseTooLarge)
    ));
    assert!(wire.output.is_empty());
}

// Native lifecycle coverage runs through the DB-free executable and Python harness.
#[cfg(feature = "rust-compat")]
#[test]
fn pre_cancelled_listener_closes_owned_listener() {
    let server = LoopbackServer::bind(0).unwrap();
    let addr = server.local_addr().unwrap();
    assert!(addr.ip().is_loopback());
    let stop = Shutdown::new();
    let signal = stop.clone();
    let (done, result) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || {
        let report = server.serve(
            &HandlerFn(sample),
            &mut Context::default(),
            ServerLimits::default(),
            &signal,
        );
        done.send(report).unwrap();
    });
    stop.request();
    assert_eq!(
        result
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .unwrap(),
        ServerReport {
            connections: 0,
            requests: 0,
            end: ServerEnd::Shutdown
        }
    );
    thread.join().unwrap();
    assert!(std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(100)).is_err());
}

#[cfg(feature = "rust-compat")]
#[test]
fn shutdown_after_response_releases_idle_connection_and_listener() {
    use std::io::BufRead;
    let server = LoopbackServer::bind(0).unwrap();
    let addr = server.local_addr().unwrap();
    let stop = Shutdown::new();
    let signal = stop.clone();
    let (done, result) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || {
        let limits = ServerLimits {
            io_timeout: Duration::from_millis(50),
            ..ServerLimits::default()
        };
        done.send(server.serve(&HandlerFn(sample), &mut Context::default(), limits, &signal))
            .unwrap();
    });
    let mut client = std::net::TcpStream::connect(addr).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    client.write_all(&get("GET", "/hello", false)).unwrap();
    let mut reader = io::BufReader::new(client);
    let mut line = String::new();
    loop {
        line.clear();
        assert!(reader.read_line(&mut line).unwrap() > 0);
        if line == "\r\n" {
            break;
        }
    }
    let mut body = [0; 5];
    reader.read_exact(&mut body).unwrap();
    assert_eq!(&body, b"hello");
    stop.request(); // No second request is needed to wake or stop the server.
    assert_eq!(
        result
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .unwrap(),
        ServerReport {
            connections: 1,
            requests: 1,
            end: ServerEnd::Shutdown
        }
    );
    thread.join().unwrap();
    let mut rest = Vec::new();
    reader.read_to_end(&mut rest).unwrap();
    assert!(rest.is_empty());
    assert!(std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(100)).is_err());
}

#[cfg(feature = "rust-compat")]
#[test]
fn invalid_listener_limits_release_the_bound_port() {
    let defaults = ServerLimits::default();
    for limits in [
        ServerLimits {
            max_connections: 0,
            ..defaults
        },
        ServerLimits {
            io_timeout: Duration::ZERO,
            ..defaults
        },
        ServerLimits {
            accept_poll: Duration::ZERO,
            ..defaults
        },
    ] {
        let server = LoopbackServer::bind(0).unwrap();
        let addr = server.local_addr().unwrap();
        assert!(matches!(
            server.serve(
                &HandlerFn(sample),
                &mut Context::default(),
                limits,
                &Shutdown::new()
            ),
            Err(ServeError::InvalidLimits)
        ));
        assert!(std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(100)).is_err());
    }
}

#[test]
fn flush_failure_stops_before_another_pipeline_dispatch() {
    let mut input = get("GET", "/hello", false);
    input.extend(get("GET", "/hello", false));
    let mut wire = Wire::new(input);
    wire.flush_fault = Some(ErrorKind::BrokenPipe);
    let mut context = Context::default();
    assert!(
        matches!(run(&mut wire, &mut context, ConnectionLimits::default(), &Shutdown::new()), Err(ServeError::Io(e)) if e.kind() == ErrorKind::BrokenPipe)
    );
    assert_eq!(context.calls, 1);
    assert_eq!(wire.flushes, 1);
}
