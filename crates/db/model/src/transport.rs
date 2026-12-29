//! Explicit value provenance before legacy byte-only query/write lowering.
//! Builders retain typed values and column formats; non-PostgreSQL Binary
//! operations reject before I/O until real BLOB transport is implemented.
use super::{Binary, BindValue, FieldCode};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportKind {
    Text,
    Binary,
}
/// Owned parameter/result substrate. NULL retains its intended representation;
/// Some(empty) remains a present value. No byte prefix determines the variant.
#[derive(Clone, PartialEq, Eq)]
pub enum TransportValue {
    Text(Option<Vec<u8>>),
    Binary(Option<Vec<u8>>),
}
/// Explicit legacy lowering capability, not an assertion of raw BLOB support.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextEncoding {
    TextOnly,
    PostgresBinaryHex,
}
#[derive(Debug, PartialEq, Eq)]
pub enum TransportError {
    UnsupportedBinary,
    InvalidBinary(FieldCode),
}
impl std::fmt::Debug for TransportValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (kind, value) = match self {
            Self::Text(v) => ("Text", v),
            Self::Binary(v) => ("Binary", v),
        };
        f.debug_tuple(kind)
            .field(&value.as_ref().map(Vec::len))
            .finish()
    }
}
impl TransportValue {
    pub fn kind(&self) -> TransportKind {
        match self {
            Self::Text(_) => TransportKind::Text,
            Self::Binary(_) => TransportKind::Binary,
        }
    }
    /// Fail closed on binary, including binary NULL, unless the caller explicitly
    /// selects the existing PostgreSQL hex text convention. No driver is enabled.
    pub fn into_text(self, encoding: TextEncoding) -> Result<Option<Vec<u8>>, TransportError> {
        match self {
            Self::Text(value) => Ok(value),
            Self::Binary(_) if encoding == TextEncoding::TextOnly => {
                Err(TransportError::UnsupportedBinary)
            }
            Self::Binary(None) => Ok(None),
            Self::Binary(Some(raw)) => Binary::new(&raw)
                .map(|v| Some(v.to_bind_bytes()))
                .map_err(TransportError::InvalidBinary),
        }
    }
}
