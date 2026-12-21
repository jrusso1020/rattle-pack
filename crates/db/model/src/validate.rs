//! Rules for present, already parsed values in a `model!` declaration.
//! Keep application validators deterministic and independent of request state.
use super::{Decimal, FieldCode, Text};
use std::ops::RangeInclusive;

/// Require a value that fits the given total and fractional digits exactly.
/// Insignificant zeros are allowed. Invalid dimensions reject all values.
pub fn decimal(precision: u16, scale: u16) -> impl Fn(&Decimal) -> Result<(), FieldCode> {
    move |value| {
        if value.fits(precision, scale) {
            Ok(())
        } else {
            Err(FieldCode::InvalidValue)
        }
    }
}

/// Match a complete, case-sensitive text value. An empty set rejects all values.
pub fn inclusion(choices: &'static [&'static str]) -> impl Fn(&Text) -> Result<(), FieldCode> {
    move |value| {
        if choices.iter().any(|s| s.as_bytes() == value.as_bytes()) {
            Ok(())
        } else {
            Err(FieldCode::NotIncluded)
        }
    }
}

/// Accept both endpoints. An empty interval rejects all values.
pub fn range(bounds: RangeInclusive<i64>) -> impl Fn(&i64) -> Result<(), FieldCode> {
    move |value| {
        if bounds.contains(value) {
            Ok(())
        } else {
            Err(FieldCode::OutOfRange {
                min: *bounds.start(),
                max: *bounds.end(),
            })
        }
    }
}

/// Name a whole-value format for translation. The predicate sees printable ASCII.
pub fn format(
    rule: &'static str,
    matches: fn(&[u8]) -> bool,
) -> impl Fn(&Text) -> Result<(), FieldCode> {
    move |value| {
        if matches(value.as_bytes()) {
            Ok(())
        } else {
            Err(FieldCode::InvalidFormat { rule })
        }
    }
}
