use pack_iotest::{ReadStep, ScriptedReader, ScriptedWriter, WriteStep};
use std::io::{ErrorKind, Read, Write};

fn main() {
    let reads = [
        ReadStep::Error(ErrorKind::Interrupted),
        ReadStep::Limit(1),
        ReadStep::Limit(2),
        ReadStep::Eof,
    ];
    let mut reader = ScriptedReader::new(b"catdog", &reads);
    let mut received = [0; 3];
    reader.read_exact(&mut received).unwrap();
    assert!(&received[..] == b"cat");
    let mut extra = [0];
    assert!(reader.read_exact(&mut extra).unwrap_err().kind() == ErrorKind::UnexpectedEof);

    let writes = [
        WriteStep::Limit(1),
        WriteStep::Error(ErrorKind::Interrupted),
    ];
    let mut writer = ScriptedWriter::new(&writes);
    writer.write_all(&received).unwrap();
    assert!(writer.written() == b"cat");
    println!("short I/O example passed");
}
