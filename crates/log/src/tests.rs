use super::*;

#[test]
fn both_formats_escape_controls_and_hide_private_fields() {
    let mut bytes = Vec::new();
    for byte in 0..32 {
        bytes.push(byte);
    }
    let controls = String::from_utf8(bytes).unwrap();
    for format in [Format::Json, Format::Text] {
        let mut out = Vec::new();
        Logger::new(Level::Trace, format, "a\"\\")
            .log(
                &mut out,
                Level::Info,
                0,
                &controls,
                &[
                    Field::Str("AuthORIZATION", "hidden"),
                    Field::Secret("user"),
                    Field::Str("label", "雪\n"),
                ],
            )
            .unwrap();
        assert_eq!(out.pop(), Some(b'\n'));
        for b in &out {
            assert!(*b >= 32);
        }
        let line = String::from_utf8(out).unwrap();
        assert!(line.contains("a\\u0022\\u005c"));
        assert!(line.contains("雪\\u000a"));
        assert!(!line.contains("hidden"));
        assert!(line.contains("[redacted]"));
    }
}

#[test]
fn validate_before_writing_and_filter_before_validation() {
    let ctx = [Field::Uint("id", 1)];
    let log = Logger::new(Level::Warn, Format::Json, "api").with(&ctx);
    let mut out = Vec::new();
    assert!(!log.log(&mut out, Level::Info, 0, "", &ctx).unwrap());
    for key in ["id", "message", "", "x\n", "x\r"] {
        assert!(matches!(
            log.log(&mut out, Level::Warn, 0, "", &[Field::Bool(key, true)]),
            Err(Error::InvalidKey)
        ));
    }
    let value = "\n".repeat(1024);
    assert!(matches!(
        log.log(&mut out, Level::Warn, 0, &value, &[Field::Str("x", &value)]),
        Err(Error::TooLarge)
    ));
    assert!(out.is_empty());
    assert!(log.log(&mut out, Level::Warn, 0, "ok", &[]).unwrap());
    assert_eq!(
        out,
        b"{\"time_us\":0,\"level\":\"WARN\",\"component\":\"api\",\"message\":\"ok\",\"id\":1}\n"
    );
}

struct Partial(bool);
impl Write for Partial {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        if self.0 {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        self.0 = true;
        Ok(1)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn reports_failure_after_short_write() {
    let log = Logger::new(Level::Info, Format::Text, "app");
    assert!(
        matches!(log.log(&mut Partial(false), Level::Error, 1, "failed", &[]), Err(Error::Sink(e)) if e.kind() == io::ErrorKind::BrokenPipe)
    );
}
