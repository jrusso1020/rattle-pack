//! Self-contained loopback fixture. All keys, signatures and times are synthetic.
use pack_webhook::{Error, LocalClaims, RequestParser, Verifier};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

fn main() {
    let wire = b"POST /events HTTP/1.1\r\nHost: localhost\r\nWebhook-Id: msg_1\r\nWebhook-Timestamp: 1700000000\r\nWebhook-Signature: v1,jvku90eXSzc803scHg2Xf6L/zE1TLUdXlYGauxy4Mfg=\r\nContent-Length: 12\r\n\r\n{\"ok\":true}\n";
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut fixture = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    fixture.write_all(wire).unwrap();
    let (mut socket, _) = listener.accept().unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut input = vec![0; wire.len()];
    socket.read_exact(&mut input).unwrap();
    let mut req = RequestParser::new(4096, 16384)
        .push(&input)
        .unwrap()
        .1
        .unwrap();
    assert_eq!(req.target, b"/events");
    let verifier = Verifier {
        current: [2; 32],
        previous: Some([1; 32]),
    };
    let mut claims = LocalClaims::new(8);
    let now = 1_700_000_000;
    if std::env::args().nth(1).as_deref() == Some("--expect-outage") {
        assert_eq!(
            verifier.receive(&req, now, 60, &mut claims).err(),
            Some(Error::Crypto)
        );
        println!("Unavailable provider rejected.");
        return;
    }
    for clock in [now - 61, now + 61] {
        assert_eq!(
            verifier.receive(&req, clock, 60, &mut claims).err(),
            Some(Error::OutsideWindow)
        );
    }
    req.body.pop();
    assert_eq!(
        verifier.receive(&req, now, 60, &mut claims).err(),
        Some(Error::InvalidSignature)
    );
    req.body.push(b'\n');
    let delivery = verifier.receive(&req, now, 60, &mut claims).unwrap();
    assert_eq!(delivery.id, b"msg_1");
    assert_eq!(delivery.body, b"{\"ok\":true}\n");
    assert_eq!(
        verifier.receive(&req, now, 60, &mut claims).err(),
        Some(Error::Replay)
    );
    println!("Accepted one signed delivery and rejected replay.");
}
