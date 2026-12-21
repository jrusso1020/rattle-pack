//! Checked PostgreSQL JSONB values for the text protocol.
use super::{BindValue, CastValue, CustomField, Decimal, FieldCode};
use FieldCode::{InvalidValue, TooLong};

mod parser;

pub(super) const LIMIT: usize = 8192;
pub(super) const DEPTH: usize = 32;

/// A JSON value, including JSON null. Use `Option<Jsonb>` for a nullable column.
/// Object order and numeric scale do not affect equality. Array order matters.
#[derive(Clone, PartialEq, Eq)]
pub struct Jsonb(Value);

#[derive(Clone, PartialEq, Eq)]
enum Value {
    Null,
    Bool(bool),
    Number(Decimal),
    String(String),
    Array(Vec<Jsonb>),
    Object(Vec<(String, Jsonb)>),
}

impl std::fmt::Debug for Jsonb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Jsonb(..)")
    }
}

impl Jsonb {
    /// Read one complete UTF-8 document. The input and encoded value each
    /// fit 8192 bytes. Arrays and objects can nest up to 32 levels.
    pub fn parse(bytes: &[u8]) -> Result<Self, FieldCode> {
        parser::parse(bytes)
    }

    pub fn null() -> Self {
        Self(Value::Null)
    }

    pub fn boolean(value: bool) -> Self {
        Self(Value::Bool(value))
    }

    pub fn integer(value: i64) -> Self {
        Self::number(Decimal::parse(value.to_string().as_bytes()).unwrap())
    }

    pub fn number(value: Decimal) -> Self {
        Self(Value::Number(value))
    }

    pub fn string(value: &str) -> Result<Self, FieldCode> {
        check_string(value)?;
        Self::checked(Value::String(value.to_owned()))
    }

    pub fn array(values: Vec<Self>) -> Result<Self, FieldCode> {
        Self::checked(Value::Array(values))
    }

    /// Keys are compared after unescaping. The last occurrence wins.
    pub fn object<K: AsRef<str>>(
        entries: impl IntoIterator<Item = (K, Self)>,
    ) -> Result<Self, FieldCode> {
        let mut fields = Vec::new();
        let mut key_budget = LIMIT;
        for (key, value) in entries {
            let key = key.as_ref();
            check_string(key)?;
            let before = fields.len();
            put(&mut fields, key.to_owned(), value);
            if fields.len() > before {
                // A new entry needs at least quotes, a colon, spacing and a value.
                key_budget = key_budget.checked_sub(key.len() + 5).ok_or(TooLong)?;
            }
        }
        Self::checked(Value::Object(fields))
    }

    pub fn is_null(&self) -> bool {
        matches!(self.0, Value::Null)
    }

    pub fn as_bool(&self) -> Option<bool> {
        if let Value::Bool(b) = self.0 {
            Some(b)
        } else {
            None
        }
    }

    pub fn as_number(&self) -> Option<&Decimal> {
        if let Value::Number(n) = &self.0 {
            Some(n)
        } else {
            None
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        if let Value::String(s) = &self.0 {
            Some(s)
        } else {
            None
        }
    }

    pub fn as_array(&self) -> Option<&[Self]> {
        if let Value::Array(values) = &self.0 {
            Some(values)
        } else {
            None
        }
    }

    /// Iterate in deterministic key order independent of the server's key order.
    pub fn as_object(&self) -> Option<&[(String, Self)]> {
        if let Value::Object(fields) = &self.0 {
            Some(fields)
        } else {
            None
        }
    }

    /// A missing name returns None. A present JSON null returns Some(Jsonb::null()).
    pub fn get(&self, key: &str) -> Option<&Self> {
        let fields = self.as_object()?;
        let index = position(fields, key).ok()?;
        Some(&fields[index].1)
    }

    fn checked(value: Value) -> Result<Self, FieldCode> {
        let json = Self(value);
        json.encode(&mut String::new(), 0)?;
        Ok(json)
    }

    // Match the spacing of PostgreSQL's jsonb output when checking size so a
    // bound document also fits on its way back through RETURNING.
    fn encode(&self, out: &mut String, depth: usize) -> Result<(), FieldCode> {
        if depth == DEPTH && matches!(self.0, Value::Array(_) | Value::Object(_)) {
            return Err(TooLong);
        }
        match &self.0 {
            Value::Null => out.push_str("null"),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Number(n) => {
                let (negative, whole, fraction) = n.parts();
                if negative {
                    out.push('-');
                }
                out.push_str(if whole.is_empty() { "0" } else { whole });
                if !fraction.is_empty() {
                    out.push('.');
                    out.push_str(fraction);
                }
            }
            Value::String(s) => quote(s, out),
            Value::Array(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i != 0 {
                        out.push_str(", ");
                    }
                    item.encode(out, depth + 1)?;
                }
                out.push(']');
            }
            Value::Object(fields) => {
                out.push('{');
                for (i, (key, value)) in fields.iter().enumerate() {
                    if i != 0 {
                        out.push_str(", ");
                    }
                    quote(key, out);
                    out.push_str(": ");
                    value.encode(out, depth + 1)?;
                }
                out.push('}');
            }
        }
        if out.len() > LIMIT {
            return Err(TooLong);
        }
        Ok(())
    }
}

pub(super) fn check_string(value: &str) -> Result<(), FieldCode> {
    if value.len() > LIMIT {
        return Err(TooLong);
    }
    if value.contains('\0') {
        return Err(InvalidValue);
    }
    Ok(())
}

fn position(fields: &[(String, Jsonb)], key: &str) -> Result<usize, usize> {
    fields.binary_search_by(|(name, _)| name.as_str().cmp(key))
}

fn put(fields: &mut Vec<(String, Jsonb)>, key: String, value: Jsonb) {
    match position(fields, &key) {
        Ok(i) => fields[i].1 = value,
        Err(i) => fields.insert(i, (key, value)),
    }
}

fn quote(value: &str, out: &mut String) {
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '\x00'..='\x1f' => out.push_str(&format!("\\u{:04x}", ch as u32)),
            _ => out.push(ch),
        }
    }
    out.push('"');
}

impl CastValue for Jsonb {
    fn cast_bytes(bytes: &[u8]) -> Result<Self, FieldCode> {
        Self::parse(bytes)
    }
}

impl BindValue for Jsonb {
    fn to_bind_bytes(&self) -> Vec<u8> {
        let mut out = String::new();
        self.encode(&mut out, 0).expect("validated JSONB");
        out.into_bytes()
    }
}

impl CustomField for Jsonb {}
