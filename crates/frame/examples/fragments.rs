use pack_frame::{encode, Decoder, FrameError};

fn main() {
    let wire = encode(&[5, 8, 13], 16).unwrap();
    let mut decoder = Decoder::new(16);
    let mut frames = Vec::new();
    assert!(decoder.push(&wire[..2], &mut frames).is_ok());
    assert!(decoder.finish() == Err(FrameError::TruncatedHeader));
    assert!(decoder.push(&wire[2..5], &mut frames).is_ok());
    assert!(decoder.finish() == Err(FrameError::TruncatedPayload));
    assert!(decoder.push(&wire[5..], &mut frames).is_ok());
    assert!(decoder.finish().is_ok());
    assert!(frames.len() == 1);
    assert!(frames[0].len() == 3);
    assert!(frames[0][0] == 5);
    assert!(frames[0][1] == 8);
    assert!(frames[0][2] == 13);
    println!("decoded 3 payload bytes across 3 fragments");
}
