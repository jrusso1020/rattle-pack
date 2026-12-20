//! Find, minimize and replay a partial-write failure on in-memory streams.
mod http_faults;
use pack_check::{assert_bytes, check, check_bytes, replay, ByteMismatch, Config};
use pack_frame::{encode, Decoder, FrameError};
use pack_iotest::{
    decode_schedule, minimize_schedule, ReadStep, Schedules, ScriptedReader, ScriptedWriter,
    WriteStep,
};
use std::io::{ErrorKind, Read, Write};

const LIMIT: u32 = 256;
const DEPTH: usize = 3;
const WRITES: [WriteStep; 2] = [
    WriteStep::Limit(5),
    WriteStep::Error(ErrorKind::Interrupted),
];
const READS: [ReadStep; 2] = [ReadStep::Limit(1), ReadStep::Error(ErrorKind::Interrupted)];

// The bug is treating the first *successful* write as a complete transfer.
fn send_once(wire: &[u8], ids: &[usize]) -> Vec<u8> {
    let steps = decode_schedule(ids, &WRITES).unwrap();
    let mut writer = ScriptedWriter::new(&steps);
    loop {
        match writer.write(wire) {
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Ok(_) => return writer.written().to_vec(),
            Err(_) => panic!("unexpected write error"),
        }
    }
}

fn compare(payload: &[u8], ids: &[usize]) -> Result<(), ByteMismatch> {
    let wire = encode(payload, LIMIT).unwrap();
    assert_bytes(&wire, &send_once(&wire, ids))
}

// Keep the last failing schedule so the example also exercises deletion of
// redundant events. The full search is 1 + 2 + 4 + 8 schedules per payload.
fn find_fault(payload: &[u8]) -> Option<(Vec<usize>, ByteMismatch)> {
    let mut schedules = Schedules::new(WRITES.len(), DEPTH);
    let mut failure = None;
    while let Some(ids) = schedules.next_schedule() {
        if let Err(diff) = compare(payload, ids) {
            failure = Some((ids.to_vec(), diff));
        }
    }
    failure
}

fn receive(wire: &[u8], reads: &[ReadStep], payload: &[u8]) -> bool {
    let mut reader = ScriptedReader::new(wire, reads);
    let mut decoder = Decoder::new(LIMIT);
    let mut frames = Vec::new();
    let mut chunk = [0; 13];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if decoder.push(&chunk[..n], &mut frames).is_err() {
                    return false;
                }
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return false,
        }
    }
    decoder.finish().is_ok()
        && frames.len() == 2
        && frames[0].as_slice() == payload
        && frames[1].is_empty()
}

// Exercise the repair on every pair of bounded write and read schedules.
// A second empty message checks whether reading ahead lost a frame boundary.
fn round_trip(payload: &[u8]) -> bool {
    let first = encode(payload, LIMIT).unwrap();
    let empty = encode(&[], LIMIT).unwrap();
    let mut writes = Schedules::new(WRITES.len(), DEPTH);
    let mut pairs = 0;
    while let Some(ids) = writes.next_schedule() {
        let steps = decode_schedule(ids, &WRITES).unwrap();
        let mut writer = ScriptedWriter::new(&steps);
        writer.write_all(&first).unwrap();
        writer.write_all(&empty).unwrap();

        let mut reads = Schedules::new(READS.len(), DEPTH);
        while let Some(ids) = reads.next_schedule() {
            let script = decode_schedule(ids, &READS).unwrap();
            if !receive(writer.written(), &script, payload) {
                return false;
            }
            pairs += 1;
        }
    }
    assert_eq!(pairs, 225);
    true
}

// A self-contained witness. v1 fixes the two write IDs and the frame limit.
// Decimal bytes avoid serializing platform-specific Debug output.
fn witness(ids: &[usize], bytes: &[u8]) -> String {
    let mut token = String::from("v1/");
    for id in ids {
        token.push_str(&id.to_string());
    }
    for byte in bytes {
        token.push('/');
        token.push_str(&byte.to_string());
    }
    token
}

fn parse_witness(token: &str) -> Option<(Vec<usize>, Vec<u8>)> {
    if token.len() > 3 + DEPTH + 4 * LIMIT as usize {
        return None;
    }
    let mut fields = token.strip_prefix("v1/")?.split('/');
    let steps = fields.next()?;
    if steps.len() > DEPTH {
        return None;
    }
    let mut ids = Vec::new();
    for byte in steps.bytes() {
        if byte != b'0' && byte != b'1' {
            return None;
        }
        ids.push((byte - b'0') as usize);
    }
    let mut payload = Vec::new();
    for field in fields {
        if payload.len() == LIMIT as usize {
            return None;
        }
        payload.push(field.parse::<u8>().ok()?);
    }
    if witness(&ids, &payload) != token {
        return None;
    }
    Some((ids, payload))
}

fn reproduce(ids: &[usize], payload: &[u8]) -> bool {
    let wire = encode(payload, LIMIT).unwrap();
    let partial = send_once(&wire, ids);
    let Err(diff) = assert_bytes(&wire, &partial) else {
        return false;
    };
    let mut broken = Decoder::new(LIMIT);
    let mut frames = Vec::new();
    broken.push(&partial, &mut frames).unwrap();
    assert_eq!(broken.finish(), Err(FrameError::TruncatedPayload));
    assert!(frames.is_empty());
    assert!(round_trip(payload));
    println!(
        "REPLAY  wrote {} of {} bytes. Missing byte at offset {}. TruncatedPayload.",
        partial.len(),
        wire.len(),
        diff.offset
    );
    true
}

pub fn main() -> u8 {
    let mut args = std::env::args().skip(1);
    if let Some(flag) = args.next() {
        if flag == "--replay" {
            if let Some(token) = args.next() {
                if args.next().is_none() {
                    if let Some((ids, payload)) = parse_witness(&token) {
                        if reproduce(&ids, &payload) {
                            return 0;
                        }
                        println!("Witness no longer fails.");
                        return 1;
                    }
                }
            }
        }
        println!("Usage: pack-demo [--replay v1/WRITE_IDS/BYTE/...]");
        return 2;
    }
    let config = Config {
        seed: 42,
        cases: 512,
        max_len: LIMIT as u16,
        max_shrink_attempts: 1024,
    };
    let report = check_bytes(config, |bytes: &[u8]| match find_fault(bytes) {
        Some((_, diff)) => Err(diff),
        None => Ok(()),
    })
    .expect_err("the single-write bug escaped");
    let failure = report.failure;
    assert_eq!(Some(failure.original.clone()), replay(config, failure.case));
    let payload = failure.shrunk;
    let (original, diff) = find_fault(&payload).unwrap();
    assert_eq!(report.mismatch, diff);
    let ids = minimize_schedule(&original, |steps: &[usize]| {
        compare(&payload, steps) == Err(diff)
    })
    .unwrap();
    assert_eq!(payload, vec![0, 0]);
    assert_eq!(ids, vec![0]);
    println!(
        "FOUND   seed {} case {} reduced {} bytes to {:?} and {:?} to {:?}",
        failure.seed,
        failure.case,
        failure.original.len(),
        payload,
        original,
        ids
    );
    println!("WITNESS {}", witness(&ids, &payload));
    assert!(reproduce(&ids, &payload));
    check(config, round_trip).unwrap();
    println!(
        "FIXED   write_all preserved both frames in {} cases x 225 schedule pairs.",
        config.cases
    );
    let mut limited = Decoder::new(LIMIT);
    let mut frames = Vec::new();
    assert_eq!(
        limited.push(&[0, 0, 1, 1], &mut frames),
        Err(FrameError::TooLarge)
    );
    assert!(frames.is_empty());
    println!("LIMIT   rejected a 257-byte claim at the header. Limit is 256.");
    http_faults::run();
    0
}
