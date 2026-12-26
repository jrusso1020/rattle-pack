use pack_http::{Request, RequestParser};
use pack_http_server::multipart::{parse, Error, Limits};

fn request(body: &str) -> Request {
    let wire = format!("POST /upload HTTP/1.1\r\nHost: localhost\r\nContent-Type: multipart/form-data; boundary=b\r\nContent-Length: {}\r\n\r\n{}", body.len(), body);
    RequestParser::new(1024, 1024)
        .push(wire.as_bytes())
        .unwrap()
        .1
        .unwrap()
}

const FIELD: &str = "Content-Disposition: form-data; name=\"x\"";

#[test]
fn inclusive_limits_and_repeated_empty_field() {
    let req = request(&format!(
        "--b\r\n{FIELD}\r\n\r\ny\r\n--b\r\n{FIELD}\r\n\r\n\r\n--b--"
    ));
    let limits = Limits {
        max_body: req.body.len(),
        max_parts: 2,
        max_headers: FIELD.len(),
        max_data: 1,
    };
    let parts = parse(&req, limits).unwrap();
    assert_eq!(parts.len(), 2);
    assert_eq!((parts[0].name, parts[1].name), ("x", "x"));
    assert_eq!(parts[0].data, b"y");
    assert!(parts[1].data.is_empty());
    for smaller in [
        Limits {
            max_body: req.body.len() - 1,
            ..limits
        },
        Limits {
            max_parts: 1,
            ..limits
        },
        Limits {
            max_headers: FIELD.len() - 1,
            ..limits
        },
        Limits {
            max_data: 0,
            ..limits
        },
    ] {
        assert_eq!(parse(&req, smaller).err(), Some(Error::TooLarge));
    }
}

#[test]
fn rejects_ambiguous_metadata_and_trailing_parts() {
    let limits = Limits {
        max_body: 1024,
        max_parts: 4,
        max_headers: 256,
        max_data: 256,
    };
    for bad in [
        format!("{FIELD}\r\n{FIELD}"),
        format!("{FIELD}; filename=\"../a\""),
        format!("{FIELD}; name=\"y\""),
        format!("{FIELD}\r\nContent-Transfer-Encoding: base64"),
        format!("{FIELD}\r\n\r\nvalue\r\n--b--\r\n--b\r\n{FIELD}"),
    ] {
        let req = request(&format!("--b\r\n{bad}\r\n\r\nz\r\n--b--"));
        assert_eq!(parse(&req, limits).err(), Some(Error::Malformed));
    }
}

#[test]
fn a_declining_upload_route_leaves_the_original_body_for_fallback() {
    use pack_http::Status;
    use pack_http_server::{Dispatcher, Fallback, Handler, HandlerFn, Response};

    let req = request(&format!("--b\r\n{FIELD}\r\n\r\nother\r\n--b--"));
    let mut app = Dispatcher::http();
    let inspect = HandlerFn(|r, _, seen: &mut bool| {
        let parts = parse(
            r,
            Limits {
                max_body: 256,
                max_headers: 64,
                max_data: 8,
                max_parts: 1,
            },
        )?;
        *seen = parts[0].data == b"other";
        Ok::<_, Error>(None)
    });
    assert!(app.route(b"POST", b"/upload", inspect));
    let fallback =
        HandlerFn(|r, _, _: &mut bool| Ok(Some(Response::new(Status::Ok, r.body.clone()))));
    let mut seen = false;
    let response = Fallback::new(app, fallback)
        .handle(&req, &[], &mut seen)
        .unwrap()
        .unwrap();
    assert!(seen);
    assert_eq!(response.body, req.body);
}
