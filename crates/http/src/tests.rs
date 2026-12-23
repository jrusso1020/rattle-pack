use super::{encode_json_response, encode_response, ParseError, Request, RequestParser, Status};

fn feed(parser: &mut RequestParser, mut bytes: &[u8], requests: &mut Vec<Request>) {
    while !bytes.is_empty() {
        let (used, next) = parser.push(bytes).unwrap();
        assert!(used > 0 && used <= bytes.len());
        if let Some(request) = next {
            requests.push(request);
        }
        bytes = &bytes[used..];
    }
}

#[test]
fn parses_pipelined_requests_at_every_split() {
    let wire = b"POST /x?q=%20 HTTP/1.1\r\nHost: example.test:8080\r\ncontent-length:\t5 \r\n\r\n\r\n\r\nZGET /y HTTP/1.1\r\nHOST: example.test\r\nConnection: keep-alive, ClOsE\r\n\r\n";
    let mut split = 0;
    while split <= wire.len() {
        let mut parser = RequestParser::new(128, 5);
        let mut requests = Vec::new();
        feed(&mut parser, &wire[..split], &mut requests);
        feed(&mut parser, &wire[split..], &mut requests);
        assert!(parser.finish().is_ok());
        assert!(requests.len() == 2);
        assert!(requests[0].method.as_slice() == b"POST");
        assert!(requests[0].target.as_slice() == b"/x?q=%20");
        assert!(requests[0].body.as_slice() == b"\r\n\r\nZ");
        assert!(!requests[0].close);
        assert!(requests[1].method.as_slice() == b"GET");
        assert!(requests[1].target.as_slice() == b"/y");
        assert!(requests[1].body.is_empty());
        assert!(requests[1].close);
        split += 1;
    }
}

#[test]
fn checks_inclusive_limits_and_sticky_failure() {
    let wire = b"POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: 1\r\n\r\nx";
    let head_len = wire.len() - 1;
    let mut exact = RequestParser::new(head_len, 1);
    let (used, parsed) = exact.push(wire).unwrap();
    assert!(used == wire.len() && parsed.unwrap().body.as_slice() == b"x");
    assert!(exact.finish().is_ok());

    let mut short_head = RequestParser::new(head_len - 1, 1);
    assert!(short_head.push(wire).unwrap_err() == ParseError::HeaderTooLarge);
    assert!(short_head.push(b"").unwrap_err() == ParseError::HeaderTooLarge);
    assert!(short_head.finish().unwrap_err() == ParseError::HeaderTooLarge);

    let mut short_body = RequestParser::new(head_len, 0);
    assert!(short_body.push(&wire[..head_len]).unwrap_err() == ParseError::BodyTooLarge);

    let mut zero_head = RequestParser::new(0, 0);
    assert!(zero_head.push(b"").unwrap().0 == 0);
    assert!(zero_head.push(b"G").unwrap_err() == ParseError::HeaderTooLarge);
}

#[test]
fn distinguishes_truncated_head_and_body_from_clean_eof() {
    let mut parser = RequestParser::new(128, 4);
    assert!(parser.finish().is_ok());
    let first = b"POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: 3\r\n";
    assert!(parser.push(first).unwrap().1.is_none());
    assert!(parser.finish().unwrap_err() == ParseError::TruncatedHead);
    assert!(parser.push(b"\r\nab").unwrap().1.is_none());
    assert!(parser.push(b"").unwrap().1.is_none());
    assert!(parser.finish().unwrap_err() == ParseError::TruncatedBody);
    assert!(parser.push(b"c").unwrap().1.unwrap().body.as_slice() == b"abc");
    assert!(parser.finish().is_ok());
}

#[test]
fn rejects_invalid_syntax_and_ambiguous_framing() {
    let bad: [&[u8]; 17] = [
        b"GET / HTTP/1.1\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: a\r\nHOST: a\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: a, b\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: a:65536\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost : a\r\n\r\n",
        b"GET / HTTP/1.1\nHost: a\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: a\r\n folded\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: a\r\nX-Test: a\0b\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: a\r\nX-Test: a\rb\r\n\r\n",
        b"GET  / HTTP/1.1\r\nHost: a\r\n\r\n",
        b"GET / HTTP/1.0\r\nHost: a\r\n\r\n",
        b"GET /bad%z0 HTTP/1.1\r\nHost: a\r\n\r\n",
        b"GET /bad#xx HTTP/1.1\r\nHost: a\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: a\r\nContent-Length: 1\r\nCONTENT-LENGTH: 1\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: a\r\nContent-Length: 1, 1\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: a\r\nContent-Length: +1\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: a\r\nConnection: close,\r\n\r\n",
    ];
    for wire in bad {
        let mut parser = RequestParser::new(128, 5);
        assert!(parser.push(wire).unwrap_err() == ParseError::BadRequest);
    }
}

#[test]
fn rejects_unsupported_framing_and_expectations() {
    let mut combined = RequestParser::new(128, 3);
    let wire =
        b"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 1\r\nTransfer-Encoding: chunked\r\n\r\n";
    assert!(combined.push(wire).unwrap_err() == ParseError::UnsupportedFraming);
    let mut expectation = RequestParser::new(128, 3);
    let wire = b"POST / HTTP/1.1\r\nHost: a\r\nExpect: 100-continue\r\nContent-Length: 1\r\n\r\n";
    let error = expectation.push(wire).unwrap_err();
    assert!(error == ParseError::UnsupportedExpectation);
    assert!(error.status() == Status::ExpectationFailed);
}

#[test]
fn decimal_length_handles_padding_and_machine_overflow() {
    let mut accepted = RequestParser::new(128, 1);
    let wire = b"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 0001\r\n\r\nz";
    let (_, request) = accepted.push(wire).unwrap();
    assert!(request.unwrap().body.as_slice() == b"z");

    let mut overflowing = RequestParser::new(128, usize::MAX);
    let wire = b"GET / HTTP/1.1\r\nHost: a\r\nContent-Length: 18446744073709551616\r\n\r\n";
    assert!(overflowing.push(wire).unwrap_err() == ParseError::BodyTooLarge);
    let mut maximal = RequestParser::new(128, usize::MAX);
    let length = usize::MAX.to_string();
    let mut head = b"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: ".to_vec();
    head.extend_from_slice(length.as_bytes());
    head.extend_from_slice(b"\r\n\r\n");
    assert!(maximal.push(head.as_slice()).unwrap().1.is_none());
    assert!(maximal.finish().unwrap_err() == ParseError::TruncatedBody);
}

#[test]
fn applies_header_errors_in_source_order_before_deferred_length_validation() {
    let wire =
        b"POST / HTTP/1.1\r\nHost: local\r\nContent-Length: 9\r\nExpect: 100-continue\r\n\r\n";
    let mut parser = RequestParser::new(128, 1);
    assert!(parser.push(wire).unwrap_err() == ParseError::UnsupportedExpectation);

    let wire = b"POST / HTTP/1.1\r\nHost: local\r\ncontent-length: 9\r\nContent-Length: 1\r\nExpect: 100-continue\r\n\r\n";
    let mut parser = RequestParser::new(128, 1);
    assert!(parser.push(wire).unwrap_err() == ParseError::BadRequest);

    let wire = b"POST / HTTP/1.1\r\nContent-Length: 9\r\n\r\n";
    let mut parser = RequestParser::new(128, 1);
    assert!(parser.push(wire).unwrap_err() == ParseError::BadRequest);
}

#[test]
fn encodes_binary_and_head_responses_with_consistent_lengths() {
    let response = encode_response(Status::Created, b"\0\r\n", true, false);
    assert!(
        response.as_slice()
            == b"HTTP/1.1 201 Created\r\nContent-Length: 3\r\nContent-Type: application/octet-stream\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n\0\r\n"
    );
    let head = encode_response(Status::Ok, b"abc", false, true);
    assert!(head.as_slice() == b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nContent-Type: application/octet-stream\r\nX-Content-Type-Options: nosniff\r\n\r\n");
    let conflict = encode_json_response(Status::Conflict, b"{}", false, false);
    assert!(conflict.as_slice() == b"HTTP/1.1 409 Conflict\r\nContent-Length: 2\r\nContent-Type: application/json\r\nX-Content-Type-Options: nosniff\r\n\r\n{}");
    let head = encode_json_response(Status::Conflict, b"{}", true, true);
    assert!(head.as_slice() == b"HTTP/1.1 409 Conflict\r\nContent-Length: 2\r\nContent-Type: application/json\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n");
}

#[test]
fn checks_host_labels_decimal_ports_and_target_escape_boundaries() {
    let accepted: [&[u8]; 3] = [
        b"GET /%aF%00?key=%30 HTTP/1.1\r\nHost: a-b.example:1\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: 127.0.0.1:65535\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: a:00001\r\n\r\n",
    ];
    for wire in accepted {
        let mut parser = RequestParser::new(128, 0);
        let (used, parsed) = parser.push(wire).unwrap();
        assert!(used == wire.len());
        assert!(parsed.unwrap().body.is_empty());
    }

    let rejected: [&[u8]; 8] = [
        b"GET /% HTTP/1.1\r\nHost: a\r\n\r\n",
        b"GET /%a HTTP/1.1\r\nHost: a\r\n\r\n",
        b"GET /%ax HTTP/1.1\r\nHost: a\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: -a.example\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: a-.example\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: a..example\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: a:0\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: a:65536\r\n\r\n",
    ];
    for wire in rejected {
        let mut parser = RequestParser::new(128, 0);
        assert!(parser.push(wire).unwrap_err() == ParseError::BadRequest);
    }
}

#[test]
fn typed_response_fields_preserve_framing_and_allow() {
    use crate::{encode_response_fields, ContentType, ResponseFieldError};
    let allowed = vec![b"GET".to_vec(), b"HEAD".to_vec()];
    let wire = encode_response_fields(
        Status::MethodNotAllowed,
        b"",
        true,
        true,
        ContentType::Binary,
        &allowed,
    )
    .unwrap();
    assert!(wire.starts_with(b"HTTP/1.1 405 Method Not Allowed\r\n"));
    assert!(wire.windows(18).any(|w| w == b"Allow: GET, HEAD\r\n"));
    assert!(wire.ends_with(b"\r\n\r\n"));
    assert_eq!(
        encode_response_fields(Status::Ok, b"abc", false, false, ContentType::Binary, &[]).unwrap(),
        encode_response(Status::Ok, b"abc", false, false)
    );
    assert_eq!(
        encode_response_fields(
            Status::MethodNotAllowed,
            b"",
            false,
            false,
            ContentType::Binary,
            &[]
        ),
        Err(ResponseFieldError::InvalidAllow)
    );
    assert_eq!(
        encode_response_fields(
            Status::Ok,
            b"",
            false,
            false,
            ContentType::Binary,
            &[b"get".to_vec()]
        ),
        Err(ResponseFieldError::InvalidAllow)
    );
}

#[test]
fn retains_headers_across_splits_and_redacts_request_debug() {
    let wire = b"POST /?secret=synthetic HTTP/1.1\r\nHost: localhost\r\nX-A: one \t\r\nx-a:\t two\r\nAuthorization: synthetic-only\r\nContent-Length: 1\r\n\r\nxGET / HTTP/1.1\r\nHost: localhost\r\n\r\n";
    for split in 0..=wire.len() {
        let mut parser = RequestParser::new(160, 1);
        let mut requests = Vec::new();
        feed(&mut parser, &wire[..split], &mut requests);
        feed(&mut parser, &wire[split..], &mut requests);
        assert_eq!(requests.len(), 2);
        assert_eq!(
            requests[0].header_values(b"X-a"),
            vec![b"one".as_slice(), b"two".as_slice()]
        );
        assert_eq!(requests[0].headers.len(), 5);
        assert_eq!(requests[1].headers.len(), 1);
        assert_eq!(format!("{:?}", requests[0]), "Request(..)");
    }
}

#[test]
fn application_response_headers_are_bounded_and_cannot_inject_or_frame() {
    use super::{
        encode_response_headers, validate_response_headers, ContentType, ResponseFieldError,
    };
    let field = |name: &[u8], value: &[u8]| vec![(name.to_vec(), value.to_vec())];
    for name in [
        b"Content-Length".as_slice(),
        b"CONNECTION",
        b"transfer-encoding",
        b"Trailer",
        b"Content-Type",
        b"Allow",
        b"Upgrade",
        b"TE",
        b"Keep-Alive",
        b"Proxy-Connection",
        b"Host",
        b"Proxy-Authorization",
    ] {
        assert_eq!(
            validate_response_headers(&field(name, b"x")),
            Err(ResponseFieldError::ReservedHeader)
        );
    }
    for (name, value) in [
        (b"X Bad".as_slice(), b"x".as_slice()),
        (b"X", b"x\r\nInjected: yes"),
        (b"X", b"\0"),
        (b"X", b"\x80"),
    ] {
        assert_eq!(
            validate_response_headers(&field(name, value)),
            Err(ResponseFieldError::InvalidHeader)
        );
    }
    assert!(validate_response_headers(&field(b"X", &vec![b'a'; 4091])).is_ok());
    assert_eq!(
        validate_response_headers(&field(b"X", &vec![b'a'; 4092])),
        Err(ResponseFieldError::HeaderLimit)
    );
    assert!(validate_response_headers(&vec![(b"X".to_vec(), Vec::new()); 32]).is_ok());
    assert_eq!(
        validate_response_headers(&vec![(b"X".to_vec(), Vec::new()); 33]),
        Err(ResponseFieldError::HeaderLimit)
    );
    let headers = vec![
        (b"Set-Cookie".to_vec(), b"a=1".to_vec()),
        (b"Set-Cookie".to_vec(), b"b=2".to_vec()),
    ];
    let encoded = encode_response_headers(
        Status::Ok,
        b"abc",
        true,
        true,
        ContentType::Text,
        &[],
        &headers,
    )
    .unwrap();
    assert!(encoded.ends_with(b"Set-Cookie: a=1\r\nSet-Cookie: b=2\r\nConnection: close\r\n\r\n"));
    assert!(!encoded.ends_with(b"abc"));
}

fn response_at_splits(wire: &[u8], head: bool, expected: &[u8]) {
    use super::{ResponseLimits, ResponseParser};
    for split in 0..=wire.len() {
        let mut parser = ResponseParser::new(
            ResponseLimits {
                max_head: 512,
                max_body: 32,
                max_framing: 128,
            },
            head,
        );
        let mut complete = None;
        for part in [&wire[..split], &wire[split..]] {
            if part.is_empty() {
                continue;
            }
            let (used, value) = parser.push(part).unwrap();
            assert_eq!(used, part.len());
            if value.is_some() {
                complete = value;
            }
        }
        let response = complete.unwrap_or_else(|| parser.finish().unwrap());
        assert_eq!(response.body, expected);
        assert_eq!(format!("{:?}", response), "Response(..)");
    }
}
#[test]
fn outbound_response_partitions_and_framing() {
    response_at_splits(
        b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nX-A: one\r\nx-a: two\r\n\r\nabc",
        false,
        b"abc",
    );
    response_at_splits(b"HTTP/1.0 404 Missing\r\n\r\nabc", false, b"abc");
    response_at_splits(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n1\r\na\r\n2\r\nbc\r\n0\r\nX-End: yes\r\n\r\n", false, b"abc");
    response_at_splits(b"HTTP/1.1 200 OK\r\nContent-Length: 999\r\n\r\n", true, b"");
    response_at_splits(b"HTTP/1.1 204 Empty\r\n\r\n", false, b"");
    response_at_splits(
        b"HTTP/1.1 304 Same\r\nContent-Length: 999\r\n\r\n",
        false,
        b"",
    );
}
#[test]
fn outbound_response_rejects_ambiguity_truncation_and_limits() {
    use super::{ResponseError, ResponseLimits, ResponseParser};
    let limits = ResponseLimits {
        max_head: 128,
        max_body: 3,
        max_framing: 32,
    };
    for wire in [
        b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nContent-Length: 0\r\n\r\n".as_slice(),
        b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nTransfer-Encoding: chunked\r\n\r\n",
        b"HTTP/1.1 101 Upgrade\r\n\r\n",
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: gzip\r\n\r\n",
        b"HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: 0\r\n\r\n",
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n0\r\nContent-Length: 9\r\n\r\n",
    ] {
        let mut parser = ResponseParser::new(limits, false);
        let error = parser.push(wire).unwrap_err();
        assert_eq!(parser.push(b"ignored").unwrap_err(), error);
    }
    let head = b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\n";
    let mut parser = ResponseParser::new(
        ResponseLimits {
            max_head: head.len(),
            ..limits
        },
        false,
    );
    assert_eq!(
        parser
            .push(&[head.as_slice(), b"abcNEXT"].concat())
            .unwrap()
            .0,
        head.len() + 3
    );
    assert_eq!(
        ResponseParser::new(
            ResponseLimits {
                max_head: head.len() - 1,
                ..limits
            },
            false
        )
        .push(head)
        .unwrap_err(),
        ResponseError::HeadTooLarge
    );
    assert_eq!(
        ResponseParser::new(limits, false)
            .push(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\n")
            .unwrap_err(),
        ResponseError::BodyTooLarge
    );
    for wire in [
        b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\na".as_slice(),
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\na",
        b"HTTP/1.1 200 OK\r\n",
    ] {
        let mut parser = ResponseParser::new(limits, false);
        parser.push(wire).unwrap();
        assert_eq!(parser.finish().unwrap_err(), ResponseError::UnexpectedEof);
    }
    let wire = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n";
    assert!(ResponseParser::new(
        ResponseLimits {
            max_framing: 5,
            ..limits
        },
        false
    )
    .push(wire)
    .is_ok());
    assert_eq!(
        ResponseParser::new(
            ResponseLimits {
                max_framing: 4,
                ..limits
            },
            false
        )
        .push(wire)
        .unwrap_err(),
        ResponseError::FramingTooLarge
    );
}
