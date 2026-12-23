use super::*;
#[test]
fn construction_is_bounded_validated_and_redacted() {
    let client = Client::new(Limits::default()).unwrap();
    let address = "127.0.0.1:80".parse().unwrap();
    assert_eq!(
        Endpoint::new(Scheme::Https, address, b"example.test")
            .unwrap_err()
            .kind,
        Kind::UnsupportedTls
    );
    assert!(Endpoint::new(Scheme::Http, address, b"user@example.test").is_err());
    for target in [
        b"http://example.test/".as_slice(),
        b"/\r\nX: yes",
        b"/%z0",
        b"/#fragment",
    ] {
        assert!(client.get(target).is_err());
    }
    let mut request = client.post_json(b"/safe", b"{\"synthetic\":true}").unwrap();
    assert!(request
        .header(b"Authorization", b"Bearer synthetic-only")
        .is_ok());
    assert!(request.header(b"X-Test", b"x\r\nInjected: yes").is_err());
    for name in [
        b"Host".as_slice(),
        b"Content-Length",
        b"Connection",
        b"Transfer-Encoding",
        b"Expect",
        b"Accept-Encoding",
    ] {
        assert!(request.header(name, b"x").is_err());
    }
    assert_eq!(format!("{:?}", request), "Request(..)");
    assert_eq!(
        format!(
            "{:?}",
            Endpoint::new(Scheme::Http, address, b"example.test").unwrap()
        ),
        "Endpoint(..)"
    );
    assert!(client.post_json(b"/", &vec![b'x'; 65537]).is_err());
    let smaller = Client::new(Limits {
        max_request_body: 0,
        ..Limits::default()
    })
    .unwrap();
    assert_eq!(
        smaller
            .send(
                &Endpoint::new(Scheme::Http, address, b"example.test").unwrap(),
                &request
            )
            .unwrap_err()
            .kind,
        Kind::RequestTooLarge
    );
    assert_eq!(smaller.in_flight(), 0);
}
#[test]
fn admission_is_shared_and_released_on_drop_or_error() {
    let client = Client::new(Limits {
        max_in_flight: 1,
        ..Limits::default()
    })
    .unwrap();
    let copy = client.clone();
    let permit = client.permit().unwrap();
    assert_eq!(copy.in_flight(), 1);
    assert_eq!(copy.permit().err().unwrap().kind, Kind::Busy);
    drop(permit);
    assert_eq!(copy.in_flight(), 0);
    let request = client.get(b"/").unwrap();
    let smaller = Client::new(Limits {
        max_request_head: 1,
        ..Limits::default()
    })
    .unwrap();
    assert!(smaller
        .send(
            &Endpoint::new(
                Scheme::Http,
                "127.0.0.1:80".parse().unwrap(),
                b"example.test"
            )
            .unwrap(),
            &request
        )
        .is_err());
    assert_eq!(smaller.in_flight(), 0);
}
