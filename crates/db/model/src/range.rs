//! PostgreSQL ranges with checked finite endpoints.
use super::schema::RangeType;
use super::{
    BindValue, CastValue, CustomField, Date, Decimal, FieldCode, LocalTimestamp, Timestamp,
};
use std::ops::Bound::{self, Excluded, Included, Unbounded};
use FieldCode::{InvalidValue, TooLong};

mod sealed {
    pub trait Endpoint: Sized {
        const DISCRETE: bool = false;
        fn successor(&self) -> Option<Self> {
            None
        }
    }
}

/// The six built-in PostgreSQL range element types. The type determines
/// both canonicalization and the PostgreSQL cast for point predicates.
pub trait RangeElement: sealed::Endpoint + Ord + BindValue + CastValue {
    const TYPE: RangeType;
}

impl CastValue for i32 {
    fn cast_bytes(bytes: &[u8]) -> Result<Self, FieldCode> {
        i32::try_from(i64::cast_bytes(bytes)?).map_err(|_| InvalidValue)
    }
}

impl BindValue for i32 {
    fn to_bind_bytes(&self) -> Vec<u8> {
        i64::from(*self).to_bind_bytes()
    }
}

impl sealed::Endpoint for i32 {
    const DISCRETE: bool = true;
    fn successor(&self) -> Option<Self> {
        self.checked_add(1)
    }
}

impl sealed::Endpoint for i64 {
    const DISCRETE: bool = true;
    fn successor(&self) -> Option<Self> {
        self.checked_add(1)
    }
}

impl sealed::Endpoint for Date {
    const DISCRETE: bool = true;
    fn successor(&self) -> Option<Self> {
        Date::new(self.year(), self.month(), self.day() + 1)
            .or_else(|| Date::new(self.year(), self.month() + 1, 1))
            .or_else(|| Date::new(self.year() + 1, 1, 1))
    }
}

impl sealed::Endpoint for Decimal {}
impl sealed::Endpoint for Timestamp {}
impl sealed::Endpoint for LocalTimestamp {}

impl RangeElement for i32 {
    const TYPE: RangeType = RangeType::Integer;
}
impl RangeElement for i64 {
    const TYPE: RangeType = RangeType::BigInt;
}
impl RangeElement for Date {
    const TYPE: RangeType = RangeType::Date;
}
impl RangeElement for Decimal {
    const TYPE: RangeType = RangeType::Decimal;
}
impl RangeElement for Timestamp {
    const TYPE: RangeType = RangeType::Timestamp;
}
impl RangeElement for LocalTimestamp {
    const TYPE: RangeType = RangeType::LocalTimestamp;
}

/// A PostgreSQL range. Empty, unbounded and SQL NULL are distinct.
/// Integer and date bounds are normalized to inclusive lower and exclusive
/// upper limits before comparison, change tracking or binding.
#[derive(Clone, PartialEq, Eq)]
pub struct PgRange<T>(Option<(Bound<T>, Bound<T>)>);

impl<T> std::fmt::Debug for PgRange<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() {
            "PgRange(..)"
        } else {
            "PgRange(empty)"
        })
    }
}

fn endpoint<T>(bound: &Bound<T>) -> Option<&T> {
    match bound {
        Included(v) | Excluded(v) => Some(v),
        Unbounded => None,
    }
}

impl<T: RangeElement> PgRange<T> {
    pub fn empty() -> Self {
        Self(None)
    }

    pub fn unbounded() -> Self {
        Self(Some((Unbounded, Unbounded)))
    }

    pub fn half_open(start: T, end: T) -> Result<Self, FieldCode> {
        Self::new(Included(start), Excluded(end))
    }

    /// Use std::ops::Bound for each end. Reversed input and a discrete
    /// successor outside the supported scalar domain are rejected.
    pub fn new(mut lower: Bound<T>, mut upper: Bound<T>) -> Result<Self, FieldCode> {
        if let (Some(a), Some(b)) = (endpoint(&lower), endpoint(&upper)) {
            if a > b {
                return Err(InvalidValue);
            }
            if a == b && (matches!(lower, Excluded(_)) || matches!(upper, Excluded(_))) {
                return Ok(Self::empty());
            }
        }
        if T::DISCRETE {
            if let Excluded(start) = lower {
                lower = Included(start.successor().ok_or(InvalidValue)?);
            }
            if let Included(end) = upper {
                upper = Excluded(end.successor().ok_or(InvalidValue)?);
            }
            if let (Included(a), Excluded(b)) = (&lower, &upper) {
                if a == b {
                    return Ok(Self::empty());
                }
            }
        }
        let result = Self(Some((lower, upper)));
        if result.to_bind_bytes().len() > 8192 {
            return Err(TooLong);
        }
        Ok(result)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    /// An empty range has no pair of bounds.
    pub fn bounds(&self) -> Option<(&Bound<T>, &Bound<T>)> {
        self.0.as_ref().map(|(lo, hi)| (lo, hi))
    }

    pub fn contains(&self, point: &T) -> bool {
        let Some((lower, upper)) = self.bounds() else {
            return false;
        };
        let above = match lower {
            Included(x) => point >= x,
            Excluded(x) => point > x,
            Unbounded => true,
        };
        above
            && match upper {
                Included(x) => point <= x,
                Excluded(x) => point < x,
                Unbounded => true,
            }
    }

    /// Read PostgreSQL range text using the scalar's input grammar. Bounds
    /// may be quoted, as in PostgreSQL's timestamp range output.
    pub fn parse(bytes: &[u8]) -> Result<Self, FieldCode> {
        if bytes.len() > 8192 {
            return Err(TooLong);
        }
        if bytes == b"empty" {
            return Ok(Self::empty());
        }
        let [first, inner @ .., last] = bytes else {
            return Err(InvalidValue);
        };
        if !matches!(first, b'[' | b'(') || !matches!(last, b']' | b')') {
            return Err(InvalidValue);
        }
        // None of the supported scalar encodings contains commas, quotes or escapes.
        let comma = inner.iter().position(|&b| b == b',').ok_or(InvalidValue)?;
        let lower = parse_bound(&inner[..comma], *first == b'[')?;
        let upper = parse_bound(&inner[comma + 1..], *last == b']')?;
        Self::new(lower, upper)
    }
}

fn parse_bound<T: RangeElement>(bytes: &[u8], inclusive: bool) -> Result<Bound<T>, FieldCode> {
    if bytes.is_empty() {
        return Ok(Unbounded);
    }
    let raw = match bytes {
        [b'"', inner @ .., b'"'] => inner,
        _ => bytes,
    };
    let value = T::decode_bytes(raw)?;
    Ok(if inclusive {
        Included(value)
    } else {
        Excluded(value)
    })
}

impl<T: RangeElement> CastValue for PgRange<T> {
    fn cast_bytes(bytes: &[u8]) -> Result<Self, FieldCode> {
        Self::parse(bytes)
    }
}

impl<T: RangeElement> BindValue for PgRange<T> {
    fn to_bind_bytes(&self) -> Vec<u8> {
        let Some((lower, upper)) = self.bounds() else {
            return b"empty".to_vec();
        };
        let mut bytes = vec![if matches!(lower, Included(_)) {
            b'['
        } else {
            b'('
        }];
        if let Some(start) = endpoint(lower) {
            bytes.extend(start.to_bind_bytes());
        }
        bytes.push(b',');
        if let Some(end) = endpoint(upper) {
            bytes.extend(end.to_bind_bytes());
        }
        bytes.push(if matches!(upper, Included(_)) {
            b']'
        } else {
            b')'
        });
        bytes
    }
}

impl<T: RangeElement> CustomField for PgRange<T> {}
