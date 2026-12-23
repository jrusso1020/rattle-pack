//! Run through scripts/http-client; only explicit loopback mock addresses are used.
use pack_http_client::{
    Client, ContentType, Endpoint, Kind, Limits, Method, Phase, ResolvedHost, ResponseError,
    ResponseLimits, Scheme,
};
use std::net::SocketAddr;
use std::time::{Duration, Instant};
fn main() {
    let port = std::env::args()
        .nth(1)
        .expect("mock port")
        .parse::<u16>()
        .unwrap();
    let address: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
    let resolved = ResolvedHost::new(
        b"upstream.test",
        &["127.0.0.2".parse().unwrap(), address.ip()],
    )
    .unwrap();
    let endpoint = resolved.endpoint(Scheme::Http, port, 1).unwrap();
    assert_eq!(
        resolved.endpoint(Scheme::Https, port, 0).unwrap_err().kind,
        Kind::UnsupportedTls
    );
    assert_eq!(
        Endpoint::new(Scheme::Https, address, b"upstream.test")
            .unwrap_err()
            .kind,
        Kind::UnsupportedTls
    );
    let limits = Limits {
        max_in_flight: 1,
        timeout: Duration::from_millis(350),
        io_timeout: Duration::from_millis(200),
        connect_timeout: Duration::from_millis(200),
        ..Limits::default()
    };
    let client = Client::new(limits).unwrap();
    // The IPv4 mock listens only on 127.0.0.1. Selecting the first address must
    // fail, even though the second snapshot address is live; there is no fallback.
    let unavailable = resolved.endpoint(Scheme::Http, port, 0).unwrap();
    let failure = client
        .send(&unavailable, &client.get(b"/fixed").unwrap())
        .unwrap_err();
    assert_eq!(failure.phase, Phase::Connect);
    assert!(!failure.request_may_have_been_sent);
    let refused = std::env::args()
        .nth(2)
        .expect("refused port")
        .parse::<u16>()
        .unwrap();
    let refused_endpoint = Endpoint::new(
        Scheme::Http,
        format!("127.0.0.1:{refused}").parse().unwrap(),
        b"upstream.test",
    )
    .unwrap();
    let refused_error = client
        .send(&refused_endpoint, &client.get(b"/").unwrap())
        .unwrap_err();
    assert_eq!(refused_error.phase, Phase::Connect);
    assert!(!refused_error.request_may_have_been_sent);

    let response = client
        .send(&endpoint, &client.get(b"/fixed").unwrap())
        .unwrap();
    assert_eq!(response.status, 200);
    assert_eq!(response.body, b"hello");
    assert_eq!(
        response.header_values(b"x-repeat"),
        vec![b"one".as_slice(), b"two".as_slice()]
    );
    let response = client
        .send(&endpoint, &client.get(b"/chunked").unwrap())
        .unwrap();
    assert_eq!(response.body, b"hello");
    assert_eq!(
        response.trailers,
        vec![(b"X-End".to_vec(), b"yes".to_vec())]
    );
    assert_eq!(
        client
            .send(&endpoint, &client.get(b"/eof").unwrap())
            .unwrap()
            .body,
        b"closed"
    );
    assert_eq!(
        client
            .send(
                &endpoint,
                &client
                    .request(Method::Head, b"/head", ContentType::Binary, &[])
                    .unwrap()
            )
            .unwrap()
            .body,
        b""
    );
    assert_eq!(
        client
            .send(&endpoint, &client.get(b"/info").unwrap())
            .unwrap()
            .body,
        b"final"
    );
    assert_eq!(
        client
            .send(&endpoint, &client.get(b"/missing").unwrap())
            .unwrap()
            .status,
        404
    );
    let mut post = client.post_json(b"/post", b"{\"value\":7}").unwrap();
    post.header(b"Authorization", b"Bearer synthetic-only")
        .unwrap();
    assert_eq!(client.send(&endpoint, &post).unwrap().body, b"saved");
    let mut redirect = client.post_json(b"/redirect", b"{}").unwrap();
    redirect
        .header(b"Authorization", b"Bearer synthetic-only")
        .unwrap();
    assert_eq!(client.send(&endpoint, &redirect).unwrap().status, 307);
    let failed = client
        .send(&endpoint, &client.post_json(b"/uncertain", b"{}").unwrap())
        .unwrap_err();
    assert!(failed.request_may_have_been_sent);
    assert_eq!(failed.phase, Phase::Read);
    for (target, expected) in [
        (b"/large".as_slice(), ResponseError::BodyTooLarge),
        (b"/ambiguous", ResponseError::UnsupportedFraming),
        (b"/bad-chunk", ResponseError::BadResponse),
        (b"/bighead", ResponseError::HeadTooLarge),
        (b"/metadata", ResponseError::FramingTooLarge),
    ] {
        let small = Client::new(Limits {
            response: pack_http_client_response_limits(),
            ..limits
        })
        .unwrap();
        assert_eq!(
            small
                .send(&endpoint, &small.get(target).unwrap())
                .unwrap_err()
                .kind,
            Kind::Response(expected)
        );
    }
    let started = Instant::now();
    let timeout = client
        .send(&endpoint, &client.get(b"/trickle").unwrap())
        .unwrap_err();
    assert_eq!(timeout.kind, Kind::Timeout);
    assert!(timeout.request_may_have_been_sent);
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(client.in_flight(), 0);
    assert_eq!(
        client
            .send(&endpoint, &client.get(b"/fixed").unwrap())
            .unwrap()
            .body,
        b"hello"
    );
    let busy_client = Client::new(Limits {
        timeout: Duration::from_secs(2),
        io_timeout: Duration::from_secs(1),
        ..limits
    })
    .unwrap();
    let child_client = busy_client.clone();
    let child_endpoint = endpoint.clone();
    let child = std::thread::spawn(move || {
        child_client
            .send(&child_endpoint, &child_client.get(b"/hold").unwrap())
            .unwrap()
            .status
    });
    let start = Instant::now();
    while busy_client.in_flight() == 0 {
        assert!(start.elapsed() < Duration::from_secs(1));
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(
        busy_client
            .send(&endpoint, &busy_client.get(b"/fixed").unwrap())
            .unwrap_err()
            .kind,
        Kind::Busy
    );
    assert_eq!(child.join().unwrap(), 200);
    assert_eq!(busy_client.in_flight(), 0);
    println!("Bounded client passed: fixed/chunked/EOF, HEAD/info, typed POST, no redirects/replay, limits, elapsed deadline and shared admission.");
}
fn pack_http_client_response_limits() -> ResponseLimits {
    ResponseLimits {
        max_head: 256,
        max_body: 8,
        max_framing: 128,
    }
}
