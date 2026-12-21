//! Gregorian calendar and wall-clock values. No session offset is applied.
use super::{before_year, digits, month_days, BindValue, CastValue, FieldCode, DAY, SECOND};
use std::fmt;

/// A Gregorian date in years 0001 through 9999.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date {
    year: u16,
    month: u8,
    day: u8,
}

impl Date {
    pub fn new(year: u16, month: u8, day: u8) -> Option<Self> {
        if !(1..=9999).contains(&year)
            || !(1..=12).contains(&month)
            || !(1..=month_days(i64::from(year), i64::from(month))).contains(&i64::from(day))
        {
            return None;
        }
        Some(Self { year, month, day })
    }

    pub fn year(self) -> u16 {
        self.year
    }
    pub fn month(self) -> u8 {
        self.month
    }
    pub fn day(self) -> u8 {
        self.day
    }

    /// Parse exactly YYYY-MM-DD.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
            return None;
        }
        Self::new(
            digits(&bytes[..4])? as u16,
            digits(&bytes[5..7])? as u8,
            digits(&bytes[8..])? as u8,
        )
    }

    pub(super) fn days_since_epoch(self) -> i64 {
        let year = i64::from(self.year);
        let mut days = before_year(year) - before_year(1970) + i64::from(self.day) - 1;
        for month in 1..i64::from(self.month) {
            days += month_days(year, month);
        }
        days
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

/// A time without time zone. PostgreSQL permits 24:00:00 as the end of a day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Time(i64);

impl Time {
    pub fn new(hour: u8, minute: u8, second: u8, microsecond: u32) -> Option<Self> {
        if minute > 59 || second > 59 || microsecond >= 1_000_000 {
            return None;
        }
        let seconds = i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second);
        let micros = seconds * SECOND + i64::from(microsecond);
        (micros <= DAY).then_some(Self(micros))
    }

    pub fn hour(self) -> u8 {
        (self.0 / SECOND / 3600) as u8
    }
    pub fn minute(self) -> u8 {
        (self.0 / SECOND / 60 % 60) as u8
    }
    pub fn second(self) -> u8 {
        (self.0 / SECOND % 60) as u8
    }
    pub fn microsecond(self) -> u32 {
        (self.0 % SECOND) as u32
    }
    pub fn micros_since_midnight(self) -> i64 {
        self.0
    }

    /// Parse HH:MM:SS with an optional fraction of one to six decimal digits.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        if !(8..=15).contains(&bytes.len()) || bytes[2] != b':' || bytes[5] != b':' {
            return None;
        }
        let mut micros = 0;
        if bytes.len() > 8 {
            if bytes[8] != b'.' || bytes.len() == 9 {
                return None;
            }
            micros = digits(&bytes[9..])? as u32;
            for _ in bytes.len()..15 {
                micros *= 10;
            }
        }
        Self::new(
            digits(&bytes[..2])? as u8,
            digits(&bytes[3..5])? as u8,
            digits(&bytes[6..8])? as u8,
            micros,
        )
    }
}

impl fmt::Display for Time {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:02}:{:02}:{:02}.{:06}",
            self.hour(),
            self.minute(),
            self.second(),
            self.microsecond()
        )
    }
}

/// A local calendar reading without an offset or time zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LocalTimestamp {
    date: Date,
    time: Time,
}

impl LocalTimestamp {
    /// Require a canonical day. Use the following date for midnight at day's end.
    pub fn new(date: Date, time: Time) -> Option<Self> {
        (time.0 < DAY).then_some(Self { date, time })
    }

    pub fn date(self) -> Date {
        self.date
    }
    pub fn time(self) -> Time {
        self.time
    }

    /// Join a date and time with a space or T. Reject all zone suffixes.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        if !(19..=26).contains(&bytes.len()) || !matches!(bytes[10], b' ' | b'T') {
            return None;
        }
        Self::new(Date::parse(&bytes[..10])?, Time::parse(&bytes[11..])?)
    }
}

impl fmt::Display for LocalTimestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}T{}", self.date, self.time)
    }
}

macro_rules! civil_value {
    ($ty:ty) => {
        impl CastValue for $ty {
            fn cast_bytes(bytes: &[u8]) -> Result<Self, FieldCode> {
                Self::parse(bytes).ok_or(FieldCode::InvalidValue)
            }
        }
        impl BindValue for $ty {
            fn to_bind_bytes(&self) -> Vec<u8> {
                self.to_string().into_bytes()
            }
        }
    };
}
civil_value!(Date);
civil_value!(Time);
civil_value!(LocalTimestamp);
