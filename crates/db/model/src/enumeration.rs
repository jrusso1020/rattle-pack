//! Explicit mappings between application variants and stored values.

/// Largest valid label in bytes. Zero indicates an invalid declaration.
#[doc(hidden)]
pub fn label_width(labels: &[&str]) -> u16 {
    let mut width = 0;
    for (i, label) in labels.iter().enumerate() {
        if super::verified::text_code(label.as_bytes(), 8192) != 0 || labels[..i].contains(label) {
            return 0;
        }
        width = width.max(label.len() as u16);
    }
    width
}

/// Declare a field with exact database labels or explicit signed integer codes.
/// Labels must be distinct, nonblank printable ASCII and fit an 8192-byte bind.
/// Use `enum Name: i64` for integer codes. No storage value depends on position.
///
/// ```
/// use pack_model::db_enum;
/// db_enum! { pub enum State { Open => "open", Closed => "closed" } }
/// db_enum! { pub enum Rank: i64 { Low => -1, High => 7 } }
/// assert_eq!(State::from_label("open"), Some(State::Open));
/// assert_eq!(Rank::High.as_i64(), 7);
/// ```
#[macro_export]
macro_rules! declare_db_enum {
    ($(#[$attr:meta])* $vis:vis enum $name:ident { $($variant:ident => $label:tt),+ $(,)? }) => {
        $(#[$attr])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        $vis enum $name { $($variant),+ }

        $crate::db_enum!(@unique [$($label),+]);

        impl $name {
            pub const VALUES: &'static [Self] = &[$(Self::$variant),+];
            pub const LABELS: &'static [&'static str] = &[$($label),+];

            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $label),+ }
            }

            pub fn from_label(label: &str) -> ::std::option::Option<Self> {
                <Self as $crate::CastValue>::cast_bytes(label.as_bytes()).ok()
            }

            fn lookup(label: &str) -> ::std::option::Option<Self> {
                match label {
                    $($label => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }

        impl $crate::CastValue for $name {
            fn cast_bytes(bytes: &[u8]) -> ::std::result::Result<Self, $crate::FieldCode> {
                let width = $crate::label_width(Self::LABELS);
                if width == 0 { return Err($crate::FieldCode::InvalidValue); }
                if let Ok(label) = ::std::str::from_utf8(bytes) {
                    if let Some(value) = Self::lookup(label) {
                        return Ok(value);
                    }
                }
                $crate::Text::parse(bytes, width)?;
                Err($crate::FieldCode::NotIncluded)
            }
        }

        impl $crate::BindValue for $name {
            fn to_bind_bytes(&self) -> ::std::vec::Vec<u8> {
                self.as_str().as_bytes().to_vec()
            }
        }
        impl $crate::CustomField for $name {
            fn valid_declaration() -> bool { $crate::label_width(Self::LABELS) != 0 }
        }
    };
    (@unique ["" $(,$rest:tt)*]) => { compile_error!("enum labels cannot be empty"); };
    (@unique [$last:tt]) => {};
    (@unique [$first:tt $(,$rest:tt)+]) => {
        const _: () = {
            macro_rules! distinct {
                ($first) => { compile_error!("enum labels must be distinct") };
                ($_other:tt) => {};
            }
            $(distinct!($rest);)+
        };
        $crate::db_enum!(@unique [$($rest),+]);
    };
    ($(#[$attr:meta])* $vis:vis enum $name:ident : i64 { $($variant:ident => $code:literal),+ $(,)? }) => {
        $(#[$attr])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[repr(i64)]
        $vis enum $name { $($variant = $code),+ }

        impl $name {
            pub const VALUES: &'static [Self] = &[$(Self::$variant),+];
            pub const CODES: &'static [i64] = &[$($code),+];

            pub fn as_i64(self) -> i64 { self as i64 }

            pub fn from_i64(value: i64) -> ::std::option::Option<Self> {
                match value {
                    $($code => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }

        impl $crate::CastValue for $name {
            fn cast_bytes(bytes: &[u8]) -> ::std::result::Result<Self, $crate::FieldCode> {
                let code = <i64 as $crate::CastValue>::cast_bytes(bytes)?;
                Self::from_i64(code).ok_or($crate::FieldCode::NotIncluded)
            }
        }

        impl $crate::BindValue for $name {
            fn to_bind_bytes(&self) -> ::std::vec::Vec<u8> {
                $crate::BindValue::to_bind_bytes(&self.as_i64())
            }
        }
        impl $crate::CustomField for $name {}
    };
}
