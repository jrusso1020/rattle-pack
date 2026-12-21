//! Typed documents stored in a single PostgreSQL JSONB column.
use super::{jsonb, BindValue, CastValue, CustomField, Decimal, FieldCode, Id, Jsonb, Text, Uuid};
use FieldCode::{InvalidValue, Required, TooLong};

mod list;
pub use list::{EmbedChange, EmbedField, EmbedListError, EmbedPatch};

/// A declared JSON name or zero-based list position.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EmbedSegment {
    Field(&'static str),
    Index(usize),
}

/// The first failing member, from the outer document inwards. Unknown keys
/// fail at their containing object without retaining caller-provided names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmbedError {
    pub path: Vec<EmbedSegment>,
    pub code: FieldCode,
}

impl From<FieldCode> for EmbedError {
    fn from(code: FieldCode) -> Self {
        Self {
            path: Vec::new(),
            code,
        }
    }
}

impl EmbedError {
    #[doc(hidden)]
    pub fn at(mut self, segment: EmbedSegment) -> Self {
        self.path.insert(0, segment);
        self
    }
}

/// Encode and decode one member of a typed JSON document. Implement both
/// directions with the same validation and preserve JSON scalar types.
pub trait EmbedValue: Sized {
    fn from_json(json: &Jsonb) -> Result<Self, EmbedError>;
    /// Start at depth zero. Increment depth when entering an object or list.
    fn to_json(&self, depth: usize) -> Result<Jsonb, EmbedError>;
}

/// A record declared with [crate::embed!] or a list of those records.
pub trait EmbeddedRecord: EmbedValue {
    /// Check a draft without consuming it, so the caller can fix any errors.
    fn validate_embed(&self) -> Result<(), EmbedError> {
        self.to_json(0).map(|_| ())
    }
}
impl<T: EmbeddedRecord> EmbeddedRecord for Vec<T> {}

/// A checked record plus its exact JSONB value. Consume with [Self::into_inner]
/// and rebuild with [Self::new] to edit. Binding never re-runs application code.
#[derive(Clone)]
pub struct Embedded<T> {
    value: T,
    document: Jsonb,
}

impl<T> std::fmt::Debug for Embedded<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Embedded(..)")
    }
}

impl<T> PartialEq for Embedded<T> {
    fn eq(&self, other: &Self) -> bool {
        self.document == other.document
    }
}
impl<T> Eq for Embedded<T> {}

impl<T: EmbeddedRecord> Embedded<T> {
    /// Validate a complete replacement before it can be passed to a write.
    pub fn new(value: T) -> Result<Self, EmbedError> {
        let document = value.to_json(0)?;
        Ok(Self { value, document })
    }

    /// Validate input and retain the original JSON shape, including omitted keys.
    pub fn parse(bytes: &[u8]) -> Result<Self, EmbedError> {
        let document = Jsonb::parse(bytes)?;
        let value = T::from_json(&document)?;
        Ok(Self { value, document })
    }

    pub fn value(&self) -> &T {
        &self.value
    }

    pub fn document(&self) -> &Jsonb {
        &self.document
    }

    pub fn into_inner(self) -> T {
        self.value
    }
}

impl<M: super::Model, T: EmbeddedRecord> super::Column<M, Embedded<T>> {
    /// Like cast, with the model field and nested validation path retained.
    pub fn cast_embed(&self, bytes: &[u8]) -> Result<Embedded<T>, EmbedError> {
        Embedded::parse(bytes)
            .and_then(|value| self.validated(value).map_err(EmbedError::from))
            .map_err(|error| error.at(EmbedSegment::Field(self.field)))
    }
}

impl<T: EmbeddedRecord> CastValue for Embedded<T> {
    fn cast_bytes(bytes: &[u8]) -> Result<Self, FieldCode> {
        Self::parse(bytes).map_err(|error| error.code)
    }
}

impl<T: EmbeddedRecord> BindValue for Embedded<T> {
    fn to_bind_bytes(&self) -> Vec<u8> {
        self.document.to_bind_bytes()
    }
}
impl<T: EmbeddedRecord> CustomField for Embedded<T> {}

fn required(json: &Jsonb) -> FieldCode {
    if json.is_null() {
        Required
    } else {
        InvalidValue
    }
}

impl<T: EmbedValue> EmbedValue for Option<T> {
    fn from_json(json: &Jsonb) -> Result<Self, EmbedError> {
        if json.is_null() {
            Ok(None)
        } else {
            T::from_json(json).map(Some)
        }
    }
    fn to_json(&self, depth: usize) -> Result<Jsonb, EmbedError> {
        match self {
            Some(value) => {
                // A present member must survive decoding as Some.
                let json = value.to_json(depth)?;
                if json.is_null() {
                    return Err(InvalidValue.into());
                }
                Ok(json)
            }
            None => Ok(Jsonb::null()),
        }
    }
}

impl<T: EmbedValue> EmbedValue for Vec<T> {
    fn from_json(json: &Jsonb) -> Result<Self, EmbedError> {
        let items = json.as_array().ok_or_else(|| required(json))?;
        items
            .iter()
            .enumerate()
            .map(|(i, item)| T::from_json(item).map_err(|error| error.at(EmbedSegment::Index(i))))
            .collect()
    }
    fn to_json(&self, depth: usize) -> Result<Jsonb, EmbedError> {
        // Each element requires at least one byte plus its separator or brackets.
        if depth >= jsonb::DEPTH || self.len() > jsonb::LIMIT / 3 {
            return Err(TooLong.into());
        }
        let mut items = Vec::new();
        let mut remaining = jsonb::LIMIT;
        for (i, item) in self.iter().enumerate() {
            let value = item
                .to_json(depth + 1)
                .map_err(|error| error.at(EmbedSegment::Index(i)))?;
            remaining = remaining
                .checked_sub(value.to_bind_bytes().len() + 2)
                .ok_or(TooLong)?;
            items.push(value);
        }
        Ok(Jsonb::array(items)?)
    }
}

impl EmbedValue for String {
    fn from_json(json: &Jsonb) -> Result<Self, EmbedError> {
        Ok(json.as_str().ok_or_else(|| required(json))?.to_owned())
    }
    fn to_json(&self, _: usize) -> Result<Jsonb, EmbedError> {
        Ok(Jsonb::string(self)?)
    }
}

impl EmbedValue for bool {
    fn from_json(json: &Jsonb) -> Result<Self, EmbedError> {
        Ok(json.as_bool().ok_or_else(|| required(json))?)
    }
    fn to_json(&self, _: usize) -> Result<Jsonb, EmbedError> {
        Ok(Jsonb::boolean(*self))
    }
}

impl EmbedValue for Decimal {
    fn from_json(json: &Jsonb) -> Result<Self, EmbedError> {
        Ok(json.as_number().ok_or_else(|| required(json))?.clone())
    }
    fn to_json(&self, _: usize) -> Result<Jsonb, EmbedError> {
        Ok(Jsonb::number(self.clone()))
    }
}

impl EmbedValue for i64 {
    fn from_json(json: &Jsonb) -> Result<Self, EmbedError> {
        let number = json.as_number().ok_or_else(|| required(json))?;
        if !number.parts().2.is_empty() {
            return Err(InvalidValue.into());
        }
        // JSONB encoding eliminates insignificant scale without a float conversion.
        Ok(Self::cast_bytes(&json.to_bind_bytes())?)
    }
    fn to_json(&self, _: usize) -> Result<Jsonb, EmbedError> {
        Ok(Jsonb::integer(*self))
    }
}

impl EmbedValue for Id {
    fn from_json(json: &Jsonb) -> Result<Self, EmbedError> {
        Ok(Id::new(i64::from_json(json)?).ok_or(FieldCode::InvalidId)?)
    }
    fn to_json(&self, _: usize) -> Result<Jsonb, EmbedError> {
        Ok(Jsonb::integer(self.get()))
    }
}

macro_rules! string_members {
    ($($ty:ty),+) => {$(
        impl EmbedValue for $ty {
            fn from_json(json: &Jsonb) -> Result<Self, EmbedError> {
                let text = json.as_str().ok_or_else(|| required(json))?;
                Ok(Self::decode_bytes(text.as_bytes())?)
            }
            fn to_json(&self, _: usize) -> Result<Jsonb, EmbedError> {
                let bytes = self.to_bind_bytes();
                Ok(Jsonb::string(std::str::from_utf8(&bytes).map_err(|_| InvalidValue)?)?)
            }
        }
    )+};
}
string_members!(
    Text,
    Uuid,
    super::Date,
    super::Time,
    super::Timestamp,
    super::LocalTimestamp
);

#[doc(hidden)]
pub fn check_embed_keys(
    names: &[&str],
    input: Option<&Jsonb>,
    depth: usize,
) -> Result<(), EmbedError> {
    if depth >= jsonb::DEPTH {
        return Err(TooLong.into());
    }
    for (i, name) in names.iter().enumerate() {
        jsonb::check_string(name)?;
        if names[..i].contains(name) {
            return Err(InvalidValue.into());
        }
    }
    if let Some(json) = input {
        let fields = json.as_object().ok_or_else(|| required(json))?;
        if fields.iter().any(|(key, _)| !names.contains(&key.as_str())) {
            return Err(InvalidValue.into());
        }
    }
    Ok(())
}

/// Declare a strict embedded JSON object. Fields accept named records, lists,
/// options and supported scalar types. Use `=> "key"` to map a field and
/// `#[validate(rule)]` for rules on the complete member, including Option.
#[macro_export]
macro_rules! declare_embed {
    (
        $(#[$attr:meta])*
        $vis:vis struct $record:ident {
            $(
                $(#[validate($rule:expr)])*
                $access:vis $field:ident : $ty:ty $(=> $source:literal)?
            ),+ $(,)?
        }
    ) => {
        $(#[$attr])*
        $vis struct $record {
            $($access $field: $ty,)+
        }
        impl $record {
            $(
                $access fn $field() -> $crate::EmbedField<Self, $ty> {
                    $crate::EmbedField::new(
                        $crate::model!(@name $field $(, $source)?),
                        |item: &Self| &item.$field,
                    )
                }
            )+
        }
        impl $crate::EmbeddedRecord for $record {}
        impl $crate::EmbedValue for $record {
            fn from_json(json: &$crate::Jsonb) -> ::std::result::Result<Self, $crate::EmbedError> {
                let keys = &[$($crate::model!(@name $field $(, $source)?)),+];
                $crate::check_embed_keys(keys, Some(json), 0)?;
                Ok(Self {
                    $($field: {
                        let name = $crate::model!(@name $field $(, $source)?);
                        let segment = $crate::EmbedSegment::Field(name);
                        let value = <$ty as $crate::EmbedValue>::from_json(
                            json.get(name).unwrap_or(&$crate::Jsonb::null())
                        ).map_err(|error| error.at(segment.clone()))?;
                        $(($rule)(&value).map_err(|code| $crate::EmbedError::from(code).at(segment.clone()))?;)*
                        value
                    },)+
                })
            }
            fn to_json(&self, depth: usize) -> ::std::result::Result<$crate::Jsonb, $crate::EmbedError> {
                let keys = &[$($crate::model!(@name $field $(, $source)?)),+];
                $crate::check_embed_keys(keys, None, depth)?;
                Ok($crate::Jsonb::object([$({
                    let name = $crate::model!(@name $field $(, $source)?);
                    let segment = $crate::EmbedSegment::Field(name);
                    $(($rule)(&self.$field).map_err(|code| $crate::EmbedError::from(code).at(segment.clone()))?;)*
                    let encoded = <$ty as $crate::EmbedValue>::to_json(&self.$field, depth + 1)
                        .map_err(|error| error.at(segment))?;
                    (name, encoded)
                }),+])?)
            }
        }
    };
}
