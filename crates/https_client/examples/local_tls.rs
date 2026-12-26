//! scripts/https-client supplies a disposable CA, loopback port and scenario.
use pack_https_client::{Cancellation, Client, HttpsClient, Kind, Limits, Origin, Phase};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let mode = args[3].as_str();
    let http = Client::new(Limits {
        max_in_flight: 1,
        max_request_body: 8388608,
        connect_timeout: Duration::from_millis(500),
        io_timeout: Duration::from_millis(400),
        timeout: Duration::from_millis(950),
        ..Limits::default()
    })
    .unwrap();
    let tls = HttpsClient::new(http.clone(), &args[1]).unwrap();
    let name = if mode == "wrong" {
        "wrong.test"
    } else {
        "upstream.test"
    };
    let url = format!("https://{name}:{}", args[2]);
    let selected = if mode == "ipv6" { "::1" } else { "127.0.0.1" };
    let ips = ["127.0.0.2".parse().unwrap(), selected.parse().unwrap()];
    let origin = Origin::new(url.as_bytes(), &ips, 1).unwrap();
    let request = if mode == "write" {
        http.post_json(b"/orders", &vec![b'x'; 8388608]).unwrap()
    } else {
        http.post_json(b"/orders", b"{}").unwrap()
    };
    let token = Arc::new(Cancellation::default());
    if mode == "precancel" {
        token.cancel();
    }
    let timer = if matches!(mode, "cancel" | "cancel-read" | "cancel-connect") {
        let other = token.clone();
        Some(std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(180));
            other.cancel();
        }))
    } else {
        None
    };
    let started = Instant::now();
    let result = tls.send(&origin, &request, &token);
    let elapsed = started.elapsed();
    if let Some(t) = timer {
        t.join().unwrap();
    }
    assert_eq!(http.in_flight(), 0);
    if matches!(mode, "success" | "eof" | "ipv6") {
        let response = result.unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"done");
        return;
    }
    let (kind, phase, sent) = match mode {
        "wrong" | "unknown" | "expired" | "missing" => (Kind::Certificate, Phase::Handshake, false),
        "plain" => (Kind::Tls, Phase::Handshake, false),
        "stall" => (Kind::Timeout, Phase::Handshake, false),
        "connect" => (Kind::Timeout, Phase::Connect, false),
        "precancel" | "cancel-connect" => (Kind::Cancelled, Phase::Connect, false),
        "cancel" => (Kind::Cancelled, Phase::Handshake, false),
        "cancel-read" => (Kind::Cancelled, Phase::Read, true),
        "read" | "drip" => (Kind::Timeout, Phase::Read, true),
        "write" => (Kind::Timeout, Phase::Write, true),
        "truncated" => (Kind::Tls, Phase::Read, true),
        _ => panic!("unknown scenario"),
    };
    let e = result.unwrap_err();
    assert_eq!(
        (e.kind, e.phase, e.request_may_have_been_sent),
        (kind, phase, sent)
    );
    if matches!(mode, "cancel" | "cancel-read" | "cancel-connect") {
        assert!(elapsed < Duration::from_millis(360));
    }
    if mode == "connect" {
        assert!(elapsed >= Duration::from_millis(480));
        assert!(elapsed < Duration::from_millis(850));
    }
    if mode == "drip" {
        assert!(elapsed >= Duration::from_millis(900));
    }
    assert!(elapsed < Duration::from_millis(1500));
}
