//! Cast decoded input into an application's explicitly writable fields.
use super::{verified, BuildError, Column, FieldCode, FieldError, Id, Model, Text};

/// Convert raw application input and decode database text for projections.
pub trait CastValue: Sized {
    fn cast_bytes(bytes: &[u8]) -> Result<Self, FieldCode>;

    /// Most scalar values use the same grammar in both places. Binary fields
    /// accept raw input but require a hex representation from the database.
    fn decode_bytes(bytes: &[u8]) -> Result<Self, FieldCode> {
        Self::cast_bytes(bytes)
    }
}

impl CastValue for Text {
    fn cast_bytes(bytes: &[u8]) -> Result<Self, FieldCode> {
        Text::parse(bytes, u16::MAX)
    }
}

impl CastValue for Id {
    fn cast_bytes(bytes: &[u8]) -> Result<Self, FieldCode> {
        Id::parse(bytes).ok_or(FieldCode::InvalidId)
    }
}

impl CastValue for i64 {
    fn cast_bytes(bytes: &[u8]) -> Result<Self, FieldCode> {
        verified::parse_integer(bytes).ok_or(FieldCode::InvalidValue)
    }
}

impl CastValue for bool {
    fn cast_bytes(bytes: &[u8]) -> Result<Self, FieldCode> {
        verified::parse_boolean(bytes).ok_or(FieldCode::InvalidValue)
    }
}

impl<M: Model, T: CastValue> Column<M, T> {
    /// Validate an external field, including model length and domain restrictions.
    pub fn cast(&self, bytes: &[u8]) -> Result<T, FieldError> {
        T::cast_bytes(bytes)
            .and_then(|value| self.validated(value))
            .map_err(|code| FieldError {
                field: self.field,
                code,
            })
    }

    pub(super) fn validated(&self, value: T) -> Result<T, FieldCode> {
        if let Some(validate) = self.validate {
            validate(&value)?;
        }
        Ok(value)
    }
}

/// A decoded input whitelist. Keys retained here are always application literals.
pub struct Params<'a> {
    entries: Vec<(&'static str, &'a [u8])>,
}

impl<'a> Params<'a> {
    pub fn new<K: AsRef<[u8]>, V: AsRef<[u8]>>(
        pairs: &'a [(K, V)],
        permitted: &[&'static str],
    ) -> Result<Self, FieldError> {
        let mut entries = Vec::new();
        for (key, value) in pairs {
            let Some(&field) = permitted
                .iter()
                .find(|name| name.as_bytes() == key.as_ref())
            else {
                return Err(FieldError {
                    field: "form",
                    code: FieldCode::InvalidValue,
                });
            };
            if entries.iter().any(|(name, _)| *name == field) {
                return Err(FieldError {
                    field,
                    code: FieldCode::InvalidValue,
                });
            }
            entries.push((field, value.as_ref()));
        }
        Ok(Self { entries })
    }

    pub fn get(&self, field: &str) -> Option<&'a [u8]> {
        self.entries
            .iter()
            .find(|(name, _)| *name == field)
            .map(|(_, bytes)| *bytes)
    }

    /// Omission returns None. A present invalid value is always an error.
    pub fn optional<M: Model, T: CastValue>(
        &self,
        column: Column<M, T>,
    ) -> Result<Option<T>, FieldError> {
        self.get(column.field)
            .map(|bytes| column.cast(bytes))
            .transpose()
    }

    pub fn required<M: Model, T: CastValue>(&self, column: Column<M, T>) -> Result<T, FieldError> {
        let field = column.field;
        self.optional(column)?.ok_or(FieldError {
            field,
            code: FieldCode::Required,
        })
    }

    #[doc(hidden)]
    pub fn collect_required<M: Model, T: CastValue>(
        &self,
        column: Result<Column<M, T>, BuildError>,
        errors: &mut Vec<FieldError>,
    ) -> Option<T> {
        let field = column.map_err(|_| FieldError {
            field: "form",
            code: FieldCode::InvalidValue,
        });
        match field.and_then(|column| self.required(column)) {
            Ok(value) => Some(value),
            Err(error) => {
                errors.push(error);
                None
            }
        }
    }
}

/// Cast required fields from a slice of decoded pairs. Unknown and repeated
/// keys fail closed. The expression runs only when every listed field succeeds.
#[macro_export]
macro_rules! cast_fields {
    ($record:ident { $($field:ident),+ $(,)? }, $params:expr => $output:expr $(,)?) => {{
        match $crate::Params::new($params, &[$(stringify!($field)),+]) {
            ::std::result::Result::Err(error) => ::std::result::Result::Err(::std::vec![error]),
            ::std::result::Result::Ok(params) => {
                let mut errors = ::std::vec::Vec::new();
                match ($(params.collect_required($record::$field(), &mut errors),)+) {
                    ($(::std::option::Option::Some($field),)+) => ::std::result::Result::Ok($output),
                    _ => ::std::result::Result::Err(errors),
                }
            }
        }
    }};
}
