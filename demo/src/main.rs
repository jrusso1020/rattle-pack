//! Demonstrate a real framing failure and check the repair on the same corpus.
use pack_check::{check, replay, Config};
use pack_frame::{encode, Decoder, FrameError};
use pack_iotest::{ReadStep, ScriptedReader, ScriptedWriter, WriteStep};
use std::io::{ErrorKind, Read, Write};

const LIMIT: u32 = 256;

// An easy mistake: a successful write is allowed to send only a prefix.
// The simulated socket has room for the header and just one byte.
fn send_once(payload: &[u8]) -> Vec<u8> {
    let wire = encode(payload, LIMIT).unwrap();
    let steps = [WriteStep::Limit(5)];
    let mut writer = ScriptedWriter::new(&steps);
    let _accepted = writer.write(&wire).unwrap();
    writer.written().to_vec()
}

fn single_write(payload: &[u8]) -> bool {
    send_once(payload) == encode(payload, LIMIT).unwrap()
}

// Exercise interruptions on both sides. A second empty message checks that
// reading ahead doesn't lose a subsequent header or invent payload bytes.
fn round_trip(payload: &[u8]) -> bool {
    let steps = [
        WriteStep::Limit(5),
        WriteStep::Error(ErrorKind::Interrupted),
        WriteStep::Limit(1),
    ];
    let mut writer = ScriptedWriter::new(&steps);
    writer.write_all(&encode(payload, LIMIT).unwrap()).unwrap();
    writer.write_all(&encode(&[], LIMIT).unwrap()).unwrap();

    let reads = [
        ReadStep::Limit(1),
        ReadStep::Error(ErrorKind::Interrupted),
        ReadStep::Limit(2),
    ];
    let mut reader = ScriptedReader::new(writer.written(), &reads);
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

fn main() {
    let config = Config {
        seed: 42,
        cases: 512,
        max_len: LIMIT as u16,
        max_shrink_attempts: 1024,
    };
    let failure = check(config, single_write).expect_err("the single-write bug escaped");
    assert_eq!(Some(failure.original.clone()), replay(config, failure.case));
    assert_eq!(failure.shrunk, vec![0, 0]);
    println!(
        "FOUND   seed {} case {} reduced {} bytes to {:?}",
        failure.seed,
        failure.case,
        failure.original.len(),
        failure.shrunk
    );

    let partial = send_once(&failure.shrunk);
    assert_eq!(partial.len(), 5);
    let mut broken = Decoder::new(LIMIT);
    let mut frames = Vec::new();
    broken.push(&partial, &mut frames).unwrap();
    assert_eq!(broken.finish(), Err(FrameError::TruncatedPayload));
    assert!(frames.is_empty());
    println!("REPLAY  wrote 5 of 6 bytes. Decoder reports TruncatedPayload.");

    assert!(round_trip(&failure.shrunk));
    check(config, round_trip).unwrap();
    println!(
        "FIXED   write_all preserved both frames in {} cases.",
        config.cases
    );

    let mut limited = Decoder::new(LIMIT);
    assert_eq!(
        limited.push(&[0, 0, 1, 1], &mut frames),
        Err(FrameError::TooLarge)
    );
    assert!(frames.is_empty());
    println!("LIMIT   rejected a 257-byte claim at the header. Limit is 256.");
}
