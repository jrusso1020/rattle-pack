//! scripts/https-client supplies a disposable CA, loopback port and scenario.
use pack_https_client::{Cancellation, Client, HttpsClient, Kind, Limits, Origin, Phase, Resolver};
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
    let name = if matches!(mode, "wrong" | "dns-wrong") {
        "wrong.test"
    } else {
        "upstream.test"
    };
    let url = format!("https://{name}:{}", args[2]);
    let selected = if matches!(mode, "ipv6" | "dns-aaaa") {
        "::1"
    } else {
        "127.0.0.1"
    };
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
    let timer = if matches!(
        mode,
        "cancel" | "cancel-read" | "cancel-connect" | "dns-cancel"
    ) {
        let other = token.clone();
        Some(std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(180));
            other.cancel();
        }))
    } else {
        None
    };
    let started = Instant::now();
    let result = if mode.starts_with("dns-") {
        let server = format!("127.0.0.1:{}", args[4]).parse().unwrap();
        let timeout = if mode == "dns-total" { 2000 } else { 450 };
        let resolver = Resolver::new(server, &ips[1..], Duration::from_millis(timeout)).unwrap();
        tls.send_resolved(url.as_bytes(), &resolver, &request, &token)
    } else {
        tls.send(&origin, &request, &token)
    };
    let elapsed = started.elapsed();
    if let Some(t) = timer {
        t.join().unwrap();
    }
    assert_eq!(http.in_flight(), 0);
    if matches!(mode, "success" | "eof" | "ipv6" | "dns-a" | "dns-aaaa") {
        let response = result.unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"done");
        return;
    }
    let (kind, phase, sent) = match mode {
        "dns-stall" | "dns-total" => (Kind::Timeout, Phase::Resolve, false),
        "dns-cancel" => (Kind::Cancelled, Phase::Resolve, false),
        "dns-denied" | "dns-owner" | "dns-count" | "dns-size" | "dns-id" => {
            (Kind::Resolution, Phase::Resolve, false)
        }
        "dns-wrong" | "wrong" | "unknown" | "expired" | "missing" => {
            (Kind::Certificate, Phase::Handshake, false)
        }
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
    if matches!(
        mode,
        "cancel" | "cancel-read" | "cancel-connect" | "dns-cancel"
    ) {
        assert!(elapsed < Duration::from_millis(360));
    }
    if mode == "connect" {
        assert!(elapsed >= Duration::from_millis(480));
        assert!(elapsed < Duration::from_millis(850));
    }
    if mode == "dns-stall" {
        assert!(elapsed >= Duration::from_millis(420) && elapsed < Duration::from_millis(800));
    }
    if mode == "drip" || mode == "dns-total" {
        assert!(elapsed >= Duration::from_millis(900));
    }
    assert!(elapsed < Duration::from_millis(1500));
}
