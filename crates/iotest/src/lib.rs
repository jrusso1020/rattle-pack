//! In-memory byte streams with deterministic short transfers and I/O faults.

#[cfg_attr(feature = "rust-compat", path = "rust_compat.rs")]
mod verified;

#[cfg(test)]
mod schedules;

pub use verified::{decode_schedule, minimize_schedule, Schedules};

use std::io::{Error, ErrorKind, Read, Result, Write};

/// The outcome of one nonempty read call.
#[derive(Clone, Copy)]
pub enum ReadStep {
    /// Read up to this many bytes. A limit of zero is treated as one.
    Limit(usize),
    /// Fail with this kind without consuming input.
    Error(ErrorKind),
    /// End the stream permanently, discarding any unread input.
    Eof,
}

/// A reader backed by a byte slice and a script.
pub struct ScriptedReader<'a> {
    input: &'a [u8],
    steps: &'a [ReadStep],
    next_step: usize,
}

impl<'a> ScriptedReader<'a> {
    /// After the script runs out, reads have no extra limit.
    pub fn new(input: &'a [u8], steps: &'a [ReadStep]) -> Self {
        Self {
            input,
            steps,
            next_step: 0,
        }
    }
}

impl<'a> Read for ScriptedReader<'a> {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        if buf.is_empty() || self.input.is_empty() {
            return Ok(0);
        }
        let mut limit = buf.len();
        if self.next_step < self.steps.len() {
            let step = self.steps[self.next_step];
            self.next_step += 1;
            match step {
                ReadStep::Limit(maximum) => limit = maximum.max(1),
                ReadStep::Error(kind) => return Err(Error::from(kind)),
                ReadStep::Eof => {
                    self.input = b"";
                    return Ok(0);
                }
            }
        }

        Ok(verified::read_prefix(&mut self.input, buf, limit))
    }
}

/// The outcome of one nonempty write call.
#[derive(Clone, Copy)]
pub enum WriteStep {
    /// Accept up to this many bytes. A limit of zero is treated as one.
    Limit(usize),
    /// Fail with this kind without accepting any bytes.
    Error(ErrorKind),
    /// Report zero progress on this call.
    Zero,
}

/// A writer that records the bytes accepted by its script.
pub struct ScriptedWriter<'a> {
    steps: &'a [WriteStep],
    next_step: usize,
    output: Vec<u8>,
}

impl<'a> ScriptedWriter<'a> {
    /// After the script runs out, writes accept the full buffer.
    pub fn new(steps: &'a [WriteStep]) -> Self {
        Self {
            steps,
            next_step: 0,
            output: Vec::new(),
        }
    }

    /// The bytes accepted so far, in order.
    pub fn written(&self) -> &[u8] {
        &self.output
    }
}

impl<'a> Write for ScriptedWriter<'a> {
    fn write(&mut self, buf: &[u8]) -> Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let mut limit = buf.len();
        if self.next_step < self.steps.len() {
            let step = self.steps[self.next_step];
            self.next_step += 1;
            match step {
                WriteStep::Limit(maximum) => limit = maximum.max(1),
                WriteStep::Error(kind) => return Err(Error::from(kind)),
                WriteStep::Zero => return Ok(0),
            }
        }

        Ok(verified::write_prefix(&mut self.output, buf, limit))
    }

    /// A memory-backed writer has nothing to flush. The script stays in place.
    fn flush(&mut self) -> Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{ReadStep, ScriptedReader, ScriptedWriter, WriteStep};
    use std::io::{ErrorKind, Read, Write};

    #[test]
    fn reader_recovers_from_errors_and_advances_by_actual_count() {
        let steps = [
            ReadStep::Error(ErrorKind::Interrupted),
            ReadStep::Limit(1),
            ReadStep::Error(ErrorKind::WouldBlock),
            ReadStep::Limit(99),
        ];
        let mut reader = ScriptedReader::new(b"abcd", &steps);
        let mut buf = [9; 2];
        assert!(reader.read(&mut []).unwrap() == 0);
        assert!(reader.read(&mut buf).unwrap_err().kind() == ErrorKind::Interrupted);
        assert!(buf[0] == 9 && buf[1] == 9);
        assert!(reader.read(&mut buf).unwrap() == 1);
        assert!(buf[0] == b'a' && buf[1] == 9);
        assert!(reader.read(&mut buf).unwrap_err().kind() == ErrorKind::WouldBlock);
        assert!(buf[0] == b'a' && buf[1] == 9);
        assert!(reader.read(&mut buf).unwrap() == 2);
        assert!(buf[0] == b'b' && buf[1] == b'c');
        assert!(reader.read(&mut buf).unwrap() == 1);
        assert!(buf[0] == b'd');
        assert!(reader.read(&mut buf).unwrap() == 0);
    }

    #[test]
    fn early_eof_is_permanent() {
        let steps = [
            ReadStep::Limit(0),
            ReadStep::Eof,
            ReadStep::Error(ErrorKind::WouldBlock),
        ];
        let mut reader = ScriptedReader::new(b"abc", &steps);
        let mut buf = [0; 3];
        assert!(reader.read(&mut buf).unwrap() == 1);
        assert!(buf[0] == b'a');
        assert!(reader.read_exact(&mut buf).unwrap_err().kind() == ErrorKind::UnexpectedEof);
        assert!(reader.read(&mut buf).unwrap() == 0);
    }

    #[test]
    fn empty_input_is_already_at_eof() {
        let steps = [ReadStep::Error(ErrorKind::Interrupted)];
        let mut reader = ScriptedReader::new(b"", &steps);
        let mut buf = [0];
        assert!(reader.read(&mut buf).unwrap() == 0);
    }

    #[test]
    fn writer_records_only_accepted_prefixes() {
        let steps = [
            WriteStep::Limit(0),
            WriteStep::Error(ErrorKind::WouldBlock),
            WriteStep::Zero,
            WriteStep::Limit(99),
        ];
        let mut writer = ScriptedWriter::new(&steps);
        assert!(writer.write(b"").unwrap() == 0);
        writer.flush().unwrap();
        assert!(writer.write(b"abc").unwrap() == 1);
        assert!(writer.write(b"bc").unwrap_err().kind() == ErrorKind::WouldBlock);
        assert!(writer.write(b"bc").unwrap() == 0);
        let partial = writer.written();
        assert!(partial.len() == 1 && partial[0] == b'a');
        assert!(writer.write(b"bc").unwrap() == 2);
        assert!(writer.write(b"d").unwrap() == 1);
        assert!(writer.written() == b"abcd");
    }

    #[test]
    fn enumerated_scripts_replay_write_progress_and_failure() {
        use super::{decode_schedule, Schedules};

        let alphabet = [
            WriteStep::Limit(1),
            WriteStep::Error(ErrorKind::Interrupted),
            WriteStep::Zero,
        ];
        let mut schedules = Schedules::new(alphabet.len(), 2);
        let mut seen = 0;
        while let Some(ids) = schedules.next_schedule() {
            let steps = decode_schedule(ids, &alphabet).unwrap();
            let mut writer = ScriptedWriter::new(steps.as_slice());
            let result = writer.write_all(b"cat");
            let has_zero = ids.contains(&2);
            if has_zero {
                assert!(result.unwrap_err().kind() == ErrorKind::WriteZero);
                let expected_len = if ids.len() == 2 && ids[0] == 0 { 1 } else { 0 };
                assert!(writer.written() == &b"cat"[..expected_len]);
            } else {
                result.unwrap();
                assert!(writer.written() == b"cat");
            }
            seen += 1;
        }
        assert!(seen == 13);
    }

    #[test]
    fn write_all_retries_interruption_and_reports_zero_progress() {
        let steps = [
            WriteStep::Error(ErrorKind::Interrupted),
            WriteStep::Limit(2),
            WriteStep::Zero,
        ];
        let mut writer = ScriptedWriter::new(&steps);
        assert!(writer.write_all(b"abc").unwrap_err().kind() == ErrorKind::WriteZero);
        assert!(writer.written() == b"ab");
        writer.write_all(b"c").unwrap();
        assert!(writer.written() == b"abc");
    }
}
