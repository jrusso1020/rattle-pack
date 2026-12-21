//! UUID text is distinct from an arbitrary sixteen-byte input field.
use super::{BindValue, CastValue, FieldCode};
use std::fmt;

/// A 128-bit identifier in network byte order. All UUID versions are accepted.
/// Comparison uses the same byte order as PostgreSQL's uuid type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Uuid([u8; 16]);

impl Uuid {
    pub fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }

    /// Parse exactly 8-4-4-4-12 hex digits with hyphens, in either case.
    pub fn parse(text: &[u8]) -> Option<Self> {
        fn hex(b: u8) -> Option<u8> {
            match b {
                b'0'..=b'9' => Some(b - b'0'),
                b'a'..=b'f' => Some(b - b'a' + 10),
                b'A'..=b'F' => Some(b - b'A' + 10),
                _ => None,
            }
        }
        if text.len() != 36 {
            return None;
        }
        let mut bytes = [0; 16];
        let mut pos = 0;
        for (i, byte) in bytes.iter_mut().enumerate() {
            if matches!(i, 4 | 6 | 8 | 10) {
                if text[pos] != b'-' {
                    return None;
                }
                pos += 1;
            }
            *byte = (hex(text[pos])? << 4) | hex(text[pos + 1])?;
            pos += 2;
        }
        Some(Self(bytes))
    }
}

impl fmt::Display for Uuid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, byte) in self.0.iter().enumerate() {
            if matches!(i, 4 | 6 | 8 | 10) {
                f.write_str("-")?;
            }
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl CastValue for Uuid {
    fn cast_bytes(bytes: &[u8]) -> Result<Self, FieldCode> {
        Self::parse(bytes).ok_or(FieldCode::InvalidValue)
    }
}

impl BindValue for Uuid {
    fn to_bind_bytes(&self) -> Vec<u8> {
        self.to_string().into_bytes()
    }
}
