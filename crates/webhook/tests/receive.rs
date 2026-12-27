use pack_webhook::{Claims, Error, LocalClaims, Request, RequestParser, Verifier};

const NOW: u64 = 1_700_000_000;
// Independent Python hmac.digest vectors for the exact bytes below.
const OLD: &str = "v1,jvku90eXSzc803scHg2Xf6L/zE1TLUdXlYGauxy4Mfg=";
const CURRENT: &str = "v1,Ik/cUlCqFI6RrkRCdjxU8OHizWIkT6JSsnKzGDGV63U=";
const RETRY: &str = "v1,zIzUCoqiG5gcNzl0NZfw2Bw3XnPZ42Fo71oMSXqIcQU=";
const VERIFY: Verifier = Verifier {
    current: [2; 32],
    previous: None,
};

fn request(time: &str, signature: &str, extra: &str) -> Request {
    let wire=format!("POST /events HTTP/1.1\r\nHost: local\r\nWebhook-Id: msg_1\r\nWebhook-Timestamp: {time}\r\nWebhook-Signature: {signature}\r\n{extra}Content-Length: 12\r\n\r\n{{\"ok\":true}}\n");
    RequestParser::new(4096, 16384)
        .push(wire.as_bytes())
        .unwrap()
        .1
        .unwrap()
}

#[test]
fn rotation_and_resigned_retries_share_one_claim() {
    let mut claims = LocalClaims::new(1);
    let old = request("1700000000", OLD, "");
    assert_eq!(
        VERIFY.receive(&old, NOW, 60, &mut claims).err(),
        Some(Error::InvalidSignature)
    );
    let both = request("1700000000", &format!("{OLD} {CURRENT}"), "");
    let verified = VERIFY.receive(&both, NOW - 60, 60, &mut claims).unwrap();
    assert_eq!(verified.timestamp, NOW);
    let retry = request("1700000001", RETRY, "");
    assert_eq!(
        VERIFY.receive(&retry, NOW + 60, 60, &mut claims).err(),
        Some(Error::Replay)
    );
    // The authenticated retry extends retention beyond the first deadline.
    assert_eq!(
        VERIFY.receive(&retry, NOW + 61, 60, &mut claims).err(),
        Some(Error::Replay)
    );
    assert_eq!(claims.claim(b"another", NOW + 62, NOW + 122), Ok(true));
}

#[test]
fn malformed_headers_and_altered_signed_inputs_never_reach_storage() {
    struct Never;
    impl Claims for Never {
        fn claim(&mut self, _: &[u8], _: u64, _: u64) -> Result<bool, Error> {
            panic!("unauthenticated claim")
        }
    }
    let check = |req: &Request| VERIFY.receive(req, NOW, 60, &mut Never).err();
    for extra in [
        "WEBHOOK-id: msg_1\r\n",
        "webhook-timestamp: 1700000000\r\n",
        "Webhook-Signature: other\r\n",
    ] {
        assert_eq!(
            check(&request("1700000000", CURRENT, extra)),
            Some(Error::Malformed)
        );
    }
    for time in ["01700000000", "+1700000000", "18446744073709551616"] {
        assert_eq!(check(&request(time, CURRENT, "")), Some(Error::Malformed));
    }
    for sig in [
        format!("{CURRENT} v1,bad"),
        format!("{CURRENT}  {OLD}"),
        CURRENT.replace("U=", "V="),
    ] {
        assert_eq!(
            check(&request("1700000000", &sig, "")),
            Some(Error::Malformed)
        );
    }
    assert_eq!(
        check(&request("1700000001", CURRENT, "")),
        Some(Error::InvalidSignature)
    );
    let mut r = request("1700000000", CURRENT, "");
    r.body[11] = 0;
    assert_eq!(check(&r), Some(Error::InvalidSignature));
    r.body[11] = b'\n';
    r.headers[1].1 = b"msg_2".to_vec();
    assert_eq!(check(&r), Some(Error::InvalidSignature));
    r.body.resize(16385, 0);
    assert_eq!(check(&r), Some(Error::Malformed));
}

#[test]
fn no_silent_skew_or_capacity_bypass() {
    let req = request("1700000000", CURRENT, "");
    let mut full = LocalClaims::new(0);
    assert_eq!(
        VERIFY.receive(&req, NOW, 0, &mut full).err(),
        Some(Error::Unavailable)
    );
    for clock in [NOW - 1, NOW + 1] {
        assert_eq!(
            VERIFY.receive(&req, clock, 0, &mut full).err(),
            Some(Error::OutsideWindow)
        );
    }
    assert_eq!(
        VERIFY.receive(&req, NOW, 301, &mut full).err(),
        Some(Error::Malformed)
    );
}
