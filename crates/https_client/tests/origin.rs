use pack_https_client::{Client, HttpsClient, Kind, Limits, Origin};

#[test]
fn only_an_unambiguous_dns_origin_and_selected_address_are_accepted() {
    let ips = ["::1".parse().unwrap()];
    for url in [
        "http://host",
        "https://user@host",
        "https://host:443:80",
        "https://host:",
        "https://host:0",
        "https://host:65536",
        "https://host:0443",
        "https://host:65535/",
        "https://host?x",
        "https://host#x",
        "https://127.0.0.1",
        "https://host\0.invalid",
        "https://host%2f.example",
        "https://host.",
    ] {
        assert_eq!(
            Origin::new(url.as_bytes(), &ips, 0).err().unwrap().kind,
            Kind::InvalidEndpoint
        );
    }
    assert!(Origin::new(b"https://host", &ips, 0).is_ok());
    assert!(Origin::new(b"https://host:65535", &ips, 0).is_ok());
    assert!(Origin::new(b"https://host", &ips, 1).is_err());
    assert!(Origin::new(b"https://host", &[ips[0]; 9], 0).is_err());
}

#[test]
fn trust_setup_fails_without_an_explicit_readable_bundle() {
    let client = Client::new(Limits::default()).unwrap();
    for file in ["", "/dev/null", "invalid\0path"] {
        let failure = HttpsClient::new(client.clone(), file).err().unwrap();
        assert_eq!(failure.kind, Kind::Tls);
        assert!(!failure.request_may_have_been_sent);
    }
}

#[test]
fn resolver_requires_a_local_stub_and_one_bounded_address_family() {
    use pack_https_client::Resolver;
    use std::time::Duration;
    let local = "127.0.0.1:53".parse().unwrap();
    let v4 = "192.0.2.1".parse().unwrap();
    let v6 = "2001:db8::1".parse().unwrap();
    let timeout = Duration::from_millis(300);
    for server in ["192.0.2.2:53", "127.0.0.1:0"] {
        assert!(Resolver::new(server.parse().unwrap(), &[v4], timeout).is_err());
    }
    assert!(Resolver::new(local, &[v4], Duration::ZERO).is_err());
    assert!(Resolver::new(local, &[], timeout).is_err());
    assert!(Resolver::new(local, &[v4, v6], timeout).is_err());
    assert!(Resolver::new(local, &[v6; 9], timeout).is_err());
    assert!(Resolver::new(local, &[v6; 8], timeout).is_ok());
}
