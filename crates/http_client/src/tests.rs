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

#[test]
fn resolved_host_is_bounded_owned_and_explicit() {
    let a: std::net::IpAddr = "127.0.0.1".parse().unwrap();
    let b: std::net::IpAddr = "::1".parse().unwrap();
    for host in [
        b"".as_slice(),
        b"127.0.0.1",
        b"::1",
        b"example.test.",
        b"x:80",
        b"user@host",
        b"-host",
        b"host-",
        b"a..b",
        b"a/b",
        b"a\r\n",
        b"caf\xc3\xa9",
    ] {
        assert!(ResolvedHost::new(host, &[a]).is_err());
    }
    assert!(ResolvedHost::new(&[b'a'; 64], &[a]).is_err());
    let longest = format!(
        "{}.{}.{}.{}",
        "a".repeat(63),
        "b".repeat(63),
        "c".repeat(63),
        "d".repeat(61)
    );
    assert_eq!(longest.len(), 253);
    assert!(ResolvedHost::new(longest.as_bytes(), &[a]).is_ok());
    assert!(ResolvedHost::new(format!("{longest}x").as_bytes(), &[a]).is_err());
    assert!(ResolvedHost::new(b"host.test", &[]).is_err());
    assert!(ResolvedHost::new(b"host.test", &[a; 9]).is_err());
    assert!(ResolvedHost::new(b"host.test", &[a; 8]).is_ok());
    let mut addresses = vec![a, b, a];
    let mut host = b"Upstream.test".to_vec();
    let resolved = ResolvedHost::new(&host, &addresses).unwrap();
    host[0] = b'X';
    addresses[0] = b;
    assert_eq!(resolved.addresses(), &[a, b, a]);
    assert_eq!(format!("{:?}", resolved), "ResolvedHost(..)");
    let endpoint = resolved.endpoint(Scheme::Http, 8080, 1).unwrap();
    assert_eq!(endpoint.address, "[::1]:8080".parse().unwrap());
    assert_eq!(endpoint.authority, b"Upstream.test:8080");
    assert_eq!(
        resolved.endpoint(Scheme::Http, 80, 0).unwrap().authority,
        b"Upstream.test"
    );
    for (port, index) in [(0, 0), (80, 3)] {
        let failure = resolved.endpoint(Scheme::Http, port, index).unwrap_err();
        assert_eq!(failure.kind, Kind::InvalidEndpoint);
        assert!(!failure.request_may_have_been_sent);
    }
    assert_eq!(
        resolved.endpoint(Scheme::Https, 0, 999).unwrap_err().kind,
        Kind::UnsupportedTls
    );
}

#[test]
fn prepared_exchange_holds_admission_until_reader_failure() {
    let client = Client::new(Limits {
        max_in_flight: 1,
        ..Limits::default()
    })
    .unwrap();
    let request = client.get(b"/").unwrap();
    let exchange = client.prepare(b"example.test", &request).unwrap();
    assert_eq!(
        client
            .clone()
            .prepare(b"example.test", &request)
            .err()
            .unwrap()
            .kind,
        Kind::Busy
    );
    let failure = exchange.receive(|buf| Ok(buf.len() + 1)).unwrap_err();
    assert_eq!(failure.kind, Kind::Io(io::ErrorKind::InvalidData));
    assert!(failure.request_may_have_been_sent);
    assert_eq!(client.in_flight(), 0);
}
