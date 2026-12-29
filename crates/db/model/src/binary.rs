//! Owned binary payloads. Application input is raw bytes, database text is hex.
use super::{BindValue, CastValue, FieldCode};
use std::fmt;

/// A small binary value. Empty bytes are distinct from a nullable field.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Binary(Vec<u8>);

impl Binary {
    /// Two hex digits per byte plus the PostgreSQL prefix fit an 8192-byte bind.
    pub const MAX_BYTES: u16 = 4095;

    /// Copy raw input. No character set or hex conversion is applied.
    pub fn new(bytes: &[u8]) -> Result<Self, FieldCode> {
        if bytes.len() > usize::from(Self::MAX_BYTES) {
            return Err(FieldCode::TooLong);
        }
        Ok(Self(bytes.to_vec()))
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for Binary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Binary({} bytes)", self.0.len())
    }
}

impl CastValue for Binary {
    fn cast_bytes(bytes: &[u8]) -> Result<Self, FieldCode> {
        Self::new(bytes)
    }

    fn decode_bytes(bytes: &[u8]) -> Result<Self, FieldCode> {
        let hex = bytes.strip_prefix(br"\x").ok_or(FieldCode::InvalidValue)?;
        if hex.len() > usize::from(Self::MAX_BYTES) * 2 {
            return Err(FieldCode::TooLong);
        }
        let (pairs, remainder) = hex.as_chunks::<2>();
        if !remainder.is_empty() {
            return Err(FieldCode::InvalidValue);
        }
        let digit = |b| super::hex_digit(b).ok_or(FieldCode::InvalidValue);
        let mut value = Vec::with_capacity(hex.len() / 2);
        for &[hi, lo] in pairs {
            value.push((digit(hi)? << 4) | digit(lo)?);
        }
        Ok(Self(value))
    }
}

impl BindValue for Binary {
    fn transport_kind() -> crate::TransportKind {
        crate::TransportKind::Binary
    }
    fn to_transport_value(&self) -> crate::TransportValue {
        crate::TransportValue::Binary(Some(self.0.clone()))
    }

    fn to_bind_bytes(&self) -> Vec<u8> {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut text = Vec::with_capacity(2 + self.0.len() * 2);
        text.extend_from_slice(br"\x");
        for &byte in &self.0 {
            text.push(HEX[usize::from(byte >> 4)]);
            text.push(HEX[usize::from(byte & 15)]);
        }
        text
    }
}
