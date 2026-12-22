//! Compare the incremental parser against complete-buffer framing on a fixed grammar.

use pack_check::{check, replay, Config};
use pack_http::{ParseError, Request, RequestParser};
use pack_iotest::{
    decode_schedule, ReadStep, Schedules, ScriptedReader, ScriptedWriter, WriteStep,
};
use std::io::{ErrorKind, Read, Write};

const HEAD_LIMIT: usize = 128;
const BODY_LIMIT: usize = 32;
const CONFIG: Config = Config {
    seed: 9132,
    cases: 16,
    max_len: BODY_LIMIT as u16,
    max_shrink_attempts: 64,
};
const READS: [ReadStep; 4] = [
    ReadStep::Limit(1),
    ReadStep::Limit(32),
    ReadStep::Error(ErrorKind::Interrupted),
    ReadStep::Eof,
];
const WRITES: [WriteStep; 5] = [
    WriteStep::Limit(1),
    WriteStep::Limit(58),
    WriteStep::Error(ErrorKind::Interrupted),
    WriteStep::Zero,
    WriteStep::Error(ErrorKind::BrokenPipe),
];

fn pipeline(payload: &[u8]) -> Vec<u8> {
    let mut wire = b"POST /items HTTP/1.1\r\nHost: local\r\nContent-Length: ".to_vec();
    wire.extend_from_slice(payload.len().to_string().as_bytes());
    wire.extend_from_slice(b"\r\n\r\n");
    wire.extend_from_slice(payload);
    wire.extend_from_slice(
        b"GET /items/1 HTTP/1.1\r\nHost: local\r\n\r\nPOST /empty HTTP/1.1\r\nHost: local\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    );
    wire
}

// An independent, non-streaming reference for this corpus's canonical syntax.
// It locates the delimiter in the full input, interprets the head as ASCII,
// and slices the body by length. It does not reuse the production parser.
fn reference(mut wire: &[u8]) -> (Vec<Request>, Result<(), ParseError>) {
    let mut requests = Vec::new();
    while !wire.is_empty() {
        let delimiter = wire.windows(4).position(|bytes| bytes == b"\r\n\r\n");
        let Some(end) = delimiter else {
            return (requests, Err(ParseError::TruncatedHead));
        };
        let head = std::str::from_utf8(&wire[..end]).unwrap();
        let mut lines = head.split("\r\n");
        let mut request_line = lines.next().unwrap().split(' ');
        let method = request_line.next().unwrap().as_bytes().to_vec();
        let target = request_line.next().unwrap().as_bytes().to_vec();
        let mut size = 0;
        let mut close = false;
        let mut headers = Vec::new();
        for line in lines {
            let (name, value) = line.split_once(':').unwrap();
            headers.push((name.as_bytes().to_vec(), value.trim().as_bytes().to_vec()));
            if let Some(length) = line.strip_prefix("Content-Length: ") {
                size = length.parse::<usize>().unwrap();
            } else if line == "Connection: close" {
                close = true;
            }
        }
        let data = &wire[end + 4..];
        if size > data.len() {
            return (requests, Err(ParseError::TruncatedBody));
        }
        requests.push(Request {
            headers,
            method,
            target,
            body: data[..size].to_vec(),
            close,
        });
        wire = &data[size..];
    }
    (requests, Ok(()))
}

fn compare(wire: &[u8], write_ids: &[usize], read_ids: &[usize]) -> bool {
    let writes = decode_schedule(write_ids, &WRITES).unwrap();
    let mut writer = ScriptedWriter::new(&writes);
    match writer.write_all(wire) {
        Ok(()) if writer.written() != wire => return false,
        Err(error)
            if error.kind() != ErrorKind::WriteZero && error.kind() != ErrorKind::BrokenPipe =>
        {
            return false;
        }
        _ => {}
    }
    let sent = writer.written();
    if sent.len() > wire.len() || sent != &wire[..sent.len()] {
        return false;
    }

    let reads = decode_schedule(read_ids, &READS).unwrap();
    let mut reader = ScriptedReader::new(sent, &reads);
    let mut observed = Vec::new();
    let mut parser = RequestParser::new(HEAD_LIMIT, BODY_LIMIT);
    let mut requests = Vec::new();
    let mut buffer = [0; 32];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                let mut chunk = &buffer[..count];
                observed.extend_from_slice(chunk);
                while !chunk.is_empty() {
                    match parser.push(chunk) {
                        Ok((used, request)) if used > 0 && used <= chunk.len() => {
                            if let Some(request) = request {
                                requests.push(request);
                            }
                            chunk = &chunk[used..];
                        }
                        _ => return false,
                    }
                }
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return false,
        }
    }

    let observed = observed.as_slice();
    if observed.len() > sent.len() || observed != &sent[..observed.len()] {
        return false;
    }
    if !read_ids.contains(&3) && observed != sent {
        return false;
    }
    let (expected, eof) = reference(observed);
    requests == expected && parser.finish() == eof
}

/// Reproduce one seed-9132 case with a bounded pair of schedule IDs.
pub fn replay_pair(case: u32, writes: &[usize], reads: &[usize]) -> Option<bool> {
    if writes.len() > 2
        || reads.len() > 2
        || writes.iter().any(|id| *id >= WRITES.len())
        || reads.iter().any(|id| *id >= READS.len())
    {
        return None;
    }
    let payload = replay(CONFIG, case)?;
    Some(compare(&pipeline(payload.as_slice()), writes, reads))
}

pub fn replay_case(case: u32) -> bool {
    replay_pair(case, &[0, 2], &[2, 0]) == Some(true)
}

pub fn run() {
    assert!(compare(b"", &[], &[]));
    assert!(compare(&pipeline(b""), &[], &[]));
    assert!(compare(&pipeline(b"\r\n\r\n\xff"), &[], &[]));
    check(CONFIG, |payload: &[u8]| {
        compare(&pipeline(payload), &[0, 2], &[2, 0])
    })
    .unwrap();
    assert!(replay_case(5));
    assert!(replay_pair(CONFIG.cases, &[], &[]).is_none());
    assert!(replay_pair(5, &[WRITES.len()], &[]).is_none());
    assert!(replay_pair(5, &[], &[0, 0, 0]).is_none());

    let payload = replay(CONFIG, 5).unwrap();
    let wire = pipeline(payload.as_slice());
    let mut writes = Schedules::new(WRITES.len(), 2);
    let mut pairs = 0;
    while let Some(write_ids) = writes.next_schedule() {
        let mut reads = Schedules::new(READS.len(), 2);
        while let Some(read_ids) = reads.next_schedule() {
            assert!(
                compare(wire.as_slice(), write_ids, read_ids),
                "HTTP differential mismatch: seed {}, case 5, writes {:?}, reads {:?}",
                CONFIG.seed,
                write_ids,
                read_ids
            );
            pairs += 1;
        }
    }
    assert!(pairs == 651);
    println!(
        "HTTP     reference agreed for {} seeded cases and {} fault pairs (seed {}, case 5).",
        CONFIG.cases, pairs, CONFIG.seed
    );
}
