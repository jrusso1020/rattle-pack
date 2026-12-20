use pack_http::RequestParser;

fn main() {
    let mut parser = RequestParser::new(512, 32);
    let first = b"POST /items HTTP/1.1\r\nHost: local\r\nContent-Length: 4\r\n\r\npi";
    let next = b"ngGET /items HTTP/1.1\r\nHost: local\r\nConnection: close\r\n\r\n";
    let (n, pending) = parser.push(first).unwrap();
    assert!(pending.is_none() && n == first.len());
    let (used, post) = parser.push(next).unwrap();
    assert_eq!(used, 2);
    assert_eq!(post.unwrap().body.as_slice(), b"ping");
    let (rest, get) = parser.push(&next[used..]).unwrap();
    assert_eq!(rest + used, next.len());
    assert!(get.unwrap().close);
    parser.finish().unwrap();
    println!("Two HTTP requests, one body split across reads.");
}
