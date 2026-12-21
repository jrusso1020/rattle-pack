use super::{BindValue, CastValue, FieldCode};

/// Exact finite decimal, bounded by the 8192-byte parameter budget.
/// Display preserves scale. Equality compares values, including signed zero.
#[derive(Clone, Debug)]
pub struct Decimal(String);

impl std::fmt::Display for Decimal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Decimal {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Parse finite decimal text with an optional minus sign and fractional digits.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.len() > 8192 {
            return None;
        }
        let text = std::str::from_utf8(bytes).ok()?;
        let abs = text.strip_prefix('-').unwrap_or(text);
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        let (whole, fraction) = abs
            .split_once('.')
            .map_or((abs, None), |(w, f)| (w, Some(f)));
        if !digits(whole) || fraction.is_some_and(|f| !digits(f)) {
            return None;
        }
        Some(Self(text.to_owned()))
    }

    // Only discard zeros that do not change the numeric value.
    pub(super) fn parts(&self) -> (bool, &str, &str) {
        let magnitude = self.0.strip_prefix('-').unwrap_or(&self.0);
        let (whole, fraction) = magnitude.split_once('.').unwrap_or((magnitude, ""));
        let whole = whole.trim_start_matches('0');
        let fraction = fraction.trim_end_matches('0');
        let negative = self.0.starts_with('-') && !(whole.is_empty() && fraction.is_empty());
        (negative, whole, fraction)
    }

    pub(crate) fn fits(&self, precision: u16, scale: u16) -> bool {
        let (_, whole, fraction) = self.parts();
        precision > 0
            && scale <= precision
            && whole.len() <= usize::from(precision - scale)
            && fraction.len() <= usize::from(scale)
    }
}

impl PartialEq for Decimal {
    fn eq(&self, other: &Self) -> bool {
        self.parts() == other.parts()
    }
}

impl Eq for Decimal {}

impl Ord for Decimal {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        let (neg, whole, fraction) = self.parts();
        let (other_neg, right, tail) = other.parts();
        if neg != other_neg {
            return other_neg.cmp(&neg);
        }
        // Leading integer and trailing fractional zeros are already stripped.
        // A longer fraction with an equal prefix must add a nonzero digit.
        let magnitude = (whole.len(), whole, fraction).cmp(&(right.len(), right, tail));
        if neg {
            magnitude.reverse()
        } else {
            magnitude
        }
    }
}

impl PartialOrd for Decimal {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl CastValue for Decimal {
    fn cast_bytes(bytes: &[u8]) -> Result<Self, FieldCode> {
        Self::parse(bytes).ok_or(FieldCode::InvalidValue)
    }
}

impl BindValue for Decimal {
    fn to_bind_bytes(&self) -> Vec<u8> {
        self.0.as_bytes().to_vec()
    }
}
