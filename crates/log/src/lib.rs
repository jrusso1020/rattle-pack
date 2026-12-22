//! Bounded, synchronous structured logging. See the structured example for
//! one request context shared by several components.
#[cfg_attr(feature = "rust-compat", path = "rust_compat.rs")]
mod verified;

use std::io::{self, Write};

/// Severity in increasing order. The minimum level is inclusive.
#[derive(Clone, Copy)]
pub enum Level {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

impl Level {
    fn parts(self) -> (u8, &'static str) {
        match self {
            Self::Trace => (0, "TRACE"),
            Self::Debug => (1, "DEBUG"),
            Self::Info => (2, "INFO"),
            Self::Warn => (3, "WARN"),
            Self::Error => (4, "ERROR"),
        }
    }
}

/// Flat JSON lines or space-separated key=value pairs with quoted strings.
#[derive(Clone, Copy)]
pub enum Format {
    Json,
    Text,
}

/// Borrowed event data. Use Secret for anything private, regardless of key.
#[derive(Clone, Copy)]
pub enum Field<'a> {
    Str(&'a str, &'a str),
    Int(&'a str, i64),
    Uint(&'a str, u64),
    Bool(&'a str, bool),
    /// Takes only the key. The secret itself never enters the logger.
    Secret(&'a str),
}

impl<'a> Field<'a> {
    fn key(self) -> &'a str {
        match self {
            Self::Str(k, _)
            | Self::Int(k, _)
            | Self::Uint(k, _)
            | Self::Bool(k, _)
            | Self::Secret(k) => k,
        }
    }
}

/// Validation failures leave the sink untouched. An I/O error can leave
/// a partial line. The caller decides how to recover or retire that sink.
#[derive(Debug)]
pub enum Error {
    InvalidKey,
    TooLarge,
    Sink(io::Error),
}

/// Immutable configuration. Copy it freely. The caller serializes access
/// to each sink and controls flushing, backpressure and retention.
#[derive(Clone, Copy)]
pub struct Logger<'a> {
    minimum: Level,
    format: Format,
    component: &'a str,
    context: &'a [Field<'a>],
}

impl<'a> Logger<'a> {
    /// Start with no context.
    pub fn new(minimum: Level, format: Format, component: &'a str) -> Self {
        Self {
            minimum,
            format,
            component,
            context: &[],
        }
    }

    /// Return a copy with replacement common fields.
    pub fn with(self, context: &'a [Field<'a>]) -> Self {
        Self { context, ..self }
    }

    /// Relabel events while retaining the same request context.
    pub fn component(self, component: &'a str) -> Self {
        Self { component, ..self }
    }

    /// Check before computing expensive field values.
    pub fn enabled(&self, level: Level) -> bool {
        verified::accepts(self.minimum.parts().0, level.parts().0)
    }

    /// Write one LF-terminated event. False means filtered, with no allocation
    /// or sink access. Supply microseconds from one consistent clock origin.
    /// Up to 32 user fields, 64 bytes per key, 1024 per string and 8192 per line.
    pub fn log<W: Write>(
        &self,
        sink: &mut W,
        level: Level,
        time_us: u64,
        message: &str,
        fields: &[Field<'_>],
    ) -> Result<bool, Error> {
        if !self.enabled(level) {
            return Ok(false);
        }
        if self.context.len() > 32 || fields.len() > 32 - self.context.len() {
            return Err(Error::TooLarge);
        }
        let mut line = Line {
            json: matches!(self.format, Format::Json),
            bytes: Vec::new(),
        };
        if line.json {
            line.bytes.push(b'{');
        }
        let header = [
            Field::Uint("time_us", time_us),
            Field::Str("level", level.parts().1),
            Field::Str("component", self.component),
            Field::Str("message", message),
        ];
        let mut keys = Vec::new();
        for group in [&header[..], self.context, fields] {
            for field in group {
                let key = field.key();
                if !valid(key) || keys.contains(&key) {
                    return Err(Error::InvalidKey);
                }
                if !keys.is_empty() {
                    line.bytes.push(if line.json { b',' } else { b' ' });
                }
                keys.push(key);
                line.field(*field)?;
            }
        }
        if line.json {
            line.bytes.push(b'}');
        }
        line.bytes.push(b'\n');
        if !verified::fits(line.bytes.len()) {
            return Err(Error::TooLarge);
        }
        sink.write_all(&line.bytes).map_err(Error::Sink)?;
        Ok(true)
    }
}

fn valid(key: &str) -> bool {
    if key.is_empty() || key.len() > 64 {
        return false;
    }
    for b in key.bytes() {
        if !b.is_ascii_alphanumeric() && b != b'_' && b != b'-' && b != b'.' {
            return false;
        }
    }
    true
}

fn sensitive(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    for part in [
        "password",
        "passwd",
        "secret",
        "authorization",
        "cookie",
        "token",
        "api_key",
        "api-key",
        "apikey",
        "credential",
        "private_key",
    ] {
        if lower.contains(part) {
            return true;
        }
    }
    false
}

struct Line {
    json: bool,
    bytes: Vec<u8>,
}

impl Line {
    fn field(&mut self, field: Field<'_>) -> Result<(), Error> {
        let key = field.key();
        if self.json {
            self.quote(key)?;
            self.bytes.push(b':');
        } else {
            self.bytes.extend_from_slice(key.as_bytes());
            self.bytes.push(b'=');
        }
        if sensitive(key) {
            return self.quote("[redacted]");
        }
        match field {
            Field::Secret(_) => self.quote("[redacted]")?,
            Field::Str(_, value) => self.quote(value)?,
            Field::Uint(_, n) => self.bytes.extend_from_slice(n.to_string().as_bytes()),
            Field::Int(_, n) => self.bytes.extend_from_slice(n.to_string().as_bytes()),
            Field::Bool(_, b) => self
                .bytes
                .extend_from_slice(if b { b"true" } else { b"false" }),
        }
        Ok(())
    }

    fn quote(&mut self, text: &str) -> Result<(), Error> {
        if text.len() > 1024 {
            return Err(Error::TooLarge);
        }
        self.bytes.push(b'"');
        let hex = b"0123456789abcdef";
        for b in text.bytes() {
            if verified::escape(b) {
                self.bytes.extend_from_slice(b"\\u00");
                self.bytes.push(hex[(b / 16) as usize]);
                self.bytes.push(hex[(b % 16) as usize]);
            } else {
                self.bytes.push(b);
            }
        }
        self.bytes.push(b'"');
        if !verified::fits(self.bytes.len()) {
            return Err(Error::TooLarge);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
