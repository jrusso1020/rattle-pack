//! A four-byte big-endian length prefix followed by that many payload bytes.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FrameError {
    /// The payload length exceeds the configured limit.
    TooLarge,
    /// The stream ended partway through a length prefix.
    TruncatedHeader,
    /// The stream ended before the declared payload length.
    TruncatedPayload,
}

/// Encode one frame. The limit counts only payload bytes.
pub fn encode(payload: &[u8], max_payload: u32) -> Result<Vec<u8>, FrameError> {
    if payload.len() as u64 > max_payload as u64 {
        return Err(FrameError::TooLarge);
    }
    let mut encoded = Vec::with_capacity(payload.len() + 4);
    encoded.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    encoded.extend_from_slice(payload);
    Ok(encoded)
}

/// Incremental decoder. Retains at most one partial frame between calls.
pub struct Decoder {
    max_payload: u32,
    header: u32,
    header_bytes: u8,
    remaining: u32,
    payload: Vec<u8>,
    rejected: bool,
}

impl Decoder {
    pub fn new(max_payload: u32) -> Self {
        Self {
            max_payload,
            header: 0,
            header_bytes: 0,
            remaining: 0,
            payload: Vec::new(),
            rejected: false,
        }
    }

    /// Consume a chunk and append completed frames in stream order.
    ///
    /// An oversized header ends decoding at that header and ignores the rest
    /// of the chunk. Frames already appended to the output remain available.
    pub fn push(&mut self, chunk: &[u8], frames: &mut Vec<Vec<u8>>) -> Result<(), FrameError> {
        if self.rejected {
            return Err(FrameError::TooLarge);
        }
        let mut index = 0;
        while index < chunk.len() {
            let byte = chunk[index];
            index += 1;
            if self.remaining > 0 {
                self.payload.push(byte);
                self.remaining -= 1;
                if self.remaining == 0 {
                    let payload = core::mem::take(&mut self.payload);
                    frames.push(payload);
                }
            } else {
                self.header = (self.header << 8) | byte as u32;
                self.header_bytes += 1;
                if self.header_bytes == 4 {
                    if self.header > self.max_payload {
                        self.rejected = true;
                        return Err(FrameError::TooLarge);
                    }
                    self.remaining = self.header;
                    self.header = 0;
                    self.header_bytes = 0;
                    if self.remaining == 0 {
                        frames.push(Vec::new());
                    }
                }
            }
        }
        Ok(())
    }

    /// Check whether EOF is at a frame boundary.
    pub fn finish(&self) -> Result<(), FrameError> {
        if self.rejected {
            return Err(FrameError::TooLarge);
        }
        if self.remaining > 0 {
            return Err(FrameError::TruncatedPayload);
        }
        if self.header_bytes > 0 {
            return Err(FrameError::TruncatedHeader);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{encode, Decoder, FrameError};

    #[test]
    fn decodes_every_split_of_concatenated_frames() {
        let wire = &[0, 0, 0, 2, 7, 255, 0, 0, 0, 0, 0, 0, 0, 1, 44];
        let mut split = 0;
        while split <= wire.len() {
            let mut decoder = Decoder::new(2);
            let mut frames = Vec::new();
            assert!(decoder.push(&wire[..split], &mut frames).is_ok());
            assert!(decoder.push(&wire[split..], &mut frames).is_ok());
            assert!(decoder.finish().is_ok());
            assert!(frames.len() == 3);
            assert!(frames[0].len() == 2);
            assert!(frames[0][0] == 7);
            assert!(frames[0][1] == 255);
            assert!(frames[1].is_empty());
            assert!(frames[2].len() == 1);
            assert!(frames[2][0] == 44);
            split += 1;
        }
    }

    #[test]
    fn reports_distinct_eof_errors() {
        let mut decoder = Decoder::new(3);
        let mut frames = Vec::new();
        assert!(decoder.finish().is_ok());
        assert!(decoder.push(&[0, 0, 0], &mut frames).is_ok());
        assert!(decoder.finish() == Err(FrameError::TruncatedHeader));
        assert!(decoder.push(&[3, 9, 8], &mut frames).is_ok());
        assert!(decoder.finish() == Err(FrameError::TruncatedPayload));
        assert!(frames.is_empty());
        assert!(decoder.push(&[7], &mut frames).is_ok());
        assert!(decoder.finish().is_ok());
        assert!(frames.len() == 1);
        assert!(frames[0].len() == 3);
    }

    #[test]
    fn preserves_completed_frames_after_oversized_header() {
        let mut decoder = Decoder::new(1);
        let mut frames = Vec::new();
        let wire = &[0, 0, 0, 1, 8, 255, 255, 255, 255, 0, 0, 0, 0];
        assert!(decoder.push(wire, &mut frames) == Err(FrameError::TooLarge));
        assert!(decoder.push(&[], &mut frames) == Err(FrameError::TooLarge));
        assert!(decoder.finish() == Err(FrameError::TooLarge));
        assert!(frames.len() == 1);
        assert!(frames[0].len() == 1);
        assert!(frames[0][0] == 8);
    }

    #[test]
    fn consumes_a_large_declared_payload_only_as_bytes_arrive() {
        let mut decoder = Decoder::new(0xffff_ffff);
        let mut frames = Vec::new();
        assert!(decoder.push(&[255, 255, 255, 255, 8], &mut frames).is_ok());
        assert!(decoder.finish() == Err(FrameError::TruncatedPayload));
        assert!(frames.is_empty());
    }

    #[test]
    fn encodes_a_multibyte_length_in_big_endian_order() {
        let payload = [42; 258];
        let wire = encode(&payload, 258).unwrap();
        assert!(wire.len() == 262);
        assert!(wire[0] == 0);
        assert!(wire[1] == 0);
        assert!(wire[2] == 1);
        assert!(wire[3] == 2);
        let mut index = 4;
        while index < wire.len() {
            assert!(wire[index] == 42);
            index += 1;
        }
        assert!(encode(&payload, 257).is_err());
    }

    #[test]
    fn accepts_empty_frames_at_zero_limit() {
        let wire = encode(&[], 0).unwrap();
        assert!(wire.len() == 4);
        let mut decoder = Decoder::new(0);
        let mut frames = Vec::new();
        assert!(decoder.push(wire.as_slice(), &mut frames).is_ok());
        assert!(decoder.finish().is_ok());
        assert!(frames.len() == 1);
        assert!(frames[0].is_empty());
    }
}
