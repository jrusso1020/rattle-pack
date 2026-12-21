//! Finite, microsecond-precision instants for PostgreSQL timestamptz.
use super::{BindValue, CastValue, FieldCode};
use std::fmt;

mod civil;
pub use civil::{Date, LocalTimestamp, Time};

const SECOND: i64 = 1_000_000;
const DAY: i64 = 86400 * SECOND;

// Number of days before January 1 in the proleptic Gregorian calendar.
fn before_year(year: i64) -> i64 {
    let n = year - 1;
    365 * n + n / 4 - n / 100 + n / 400
}

fn month_days(year: i64, month: i64) -> i64 {
    match month {
        2 => 28 + (before_year(year + 1) - before_year(year) - 365),
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

// Only called with slices of at most six digits.
fn digits(bytes: &[u8]) -> Option<i64> {
    let mut value = 0;
    for &b in bytes {
        if !b.is_ascii_digit() {
            return None;
        }
        value = value * 10 + i64::from(b - b'0');
    }
    Some(value)
}

fn offset_seconds(bytes: &[u8]) -> Option<i64> {
    if bytes == b"Z" {
        return Some(0);
    }
    let sign = match bytes.first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    // PostgreSQL omits zero offset minutes and seconds in ISO output.
    let (minutes, seconds) = match bytes.len() {
        3 => (0, 0),
        6 if bytes[3] == b':' => (digits(&bytes[4..])?, 0),
        9 if bytes[3] == b':' && bytes[6] == b':' => (digits(&bytes[4..6])?, digits(&bytes[7..])?),
        _ => return None,
    };
    let hours = digits(&bytes[1..3])?;
    if hours > 15 || minutes > 59 || seconds > 59 {
        return None;
    }
    Some(sign * (hours * 3600 + minutes * 60 + seconds))
}

/// A UTC instant in years 0001 through 9999. Equality and ordering compare
/// instants. The original zone and offset are not stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(i64);

impl Timestamp {
    /// Construct from signed microseconds since 1970-01-01T00:00:00Z.
    pub fn from_unix_micros(value: i64) -> Option<Self> {
        let range = -before_year(1970) * DAY..(before_year(10000) - before_year(1970)) * DAY;
        range.contains(&value).then_some(Self(value))
    }

    pub fn unix_micros(self) -> i64 {
        self.0
    }

    /// Parse YYYY-MM-DD, a space or T, HH:MM:SS, optional 1–6 fractional
    /// digits and Z or a signed HH, HH:MM or HH:MM:SS offset.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        if !(20..=35).contains(&bytes.len()) {
            return None;
        }
        let zone = 19
            + bytes[19..]
                .iter()
                .position(|&b| matches!(b, b'Z' | b'+' | b'-'))?;
        let local = LocalTimestamp::parse(&bytes[..zone])?;
        let offset = offset_seconds(&bytes[zone..])?;
        let micros = local.date().days_since_epoch() * DAY + local.time().micros_since_midnight();
        Self::from_unix_micros(micros - offset * SECOND)
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut days = self.0.div_euclid(DAY) + before_year(1970);
        let time = self.0.rem_euclid(DAY);
        let mut year = 1;
        let mut end = 10000;
        while year + 1 < end {
            let mid = (year + end) / 2;
            if before_year(mid) <= days {
                year = mid;
            } else {
                end = mid;
            }
        }
        days -= before_year(year);
        let mut month = 1;
        while days >= month_days(year, month) {
            days -= month_days(year, month);
            month += 1;
        }
        let seconds = time / SECOND;
        write!(
            f,
            "{year:04}-{month:02}-{:02}T{:02}:{:02}:{:02}.{:06}Z",
            days + 1,
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60,
            time % SECOND
        )
    }
}

impl CastValue for Timestamp {
    fn cast_bytes(bytes: &[u8]) -> Result<Self, FieldCode> {
        Self::parse(bytes).ok_or(FieldCode::InvalidValue)
    }
}

impl BindValue for Timestamp {
    fn to_bind_bytes(&self) -> Vec<u8> {
        self.to_string().into_bytes()
    }
}
