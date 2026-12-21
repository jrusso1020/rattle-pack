//! Frame types and the distance associated with one RANGE ordering.
use super::super::{Date, Decimal, Id, LocalTimestamp, Time, Timestamp};
use super::{BuildError, Column, Model, Order, Output, Window};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FrameMode {
    /// Count individual rows.
    Rows,
    /// Count ordering peer groups.
    Groups,
    /// Use peer boundaries or a distance specified with Window::range_by.
    Range,
}

/// Inclusive bounds. Rows and groups count positions. RANGE distances use the key's type.
#[derive(Clone, Copy)]
pub enum FrameBound<D = u16> {
    UnboundedPreceding,
    Preceding(D),
    CurrentRow,
    Following(D),
    UnboundedFollowing,
}

/// Rows removed from the frame before calculating frame-sensitive functions.
#[derive(Clone, Copy, Default)]
pub enum FrameExclusion {
    /// Retain every row inside the frame.
    #[default]
    NoOthers,
    CurrentRow,
    /// Exclude the current row and all its ordering peers.
    Group,
    /// Exclude other peers, keeping the current row if inside the frame.
    Ties,
}

/// Calendar units for dates and timestamps, or elapsed time down to microseconds.
#[derive(Clone, Copy)]
pub enum RangeInterval {
    Months(u16),
    Days(u16),
    Seconds(u32),
    Microseconds(u64),
}

// The key selects the distance type. All distances go through placeholders.
pub trait RangeKey {
    type Distance;
    fn distance(value: Self::Distance) -> Result<Vec<u8>, BuildError>;
}

macro_rules! numeric {
    ($key:ty,$distance:ty) => {
        impl RangeKey for $key {
            type Distance = $distance;
            fn distance(value: $distance) -> Result<Vec<u8>, BuildError> {
                if value < 0 {
                    return Err(BuildError::WindowFrame);
                }
                Ok(value.to_string().into_bytes())
            }
        }
    };
}
numeric!(Id, i64);
numeric!(i64, i64);
numeric!(i32, i32);
impl RangeKey for Decimal {
    type Distance = Decimal;
    fn distance(value: Decimal) -> Result<Vec<u8>, BuildError> {
        if value.parts().0 {
            return Err(BuildError::WindowFrame);
        }
        Ok(value.as_str().as_bytes().to_vec())
    }
}

impl RangeInterval {
    fn encode(self, calendar: bool) -> Result<Vec<u8>, BuildError> {
        let text = match self {
            Self::Months(n) if calendar => format!("{n} months"),
            Self::Days(n) if calendar => format!("{n} days"),
            Self::Seconds(n) => format!("{n} seconds"),
            Self::Microseconds(n) if n <= i64::MAX as u64 => format!("{n} microseconds"),
            _ => return Err(BuildError::WindowFrame),
        };
        Ok(text.into_bytes())
    }
}
macro_rules! temporal {
    ($key:ty,$calendar:expr) => {
        impl RangeKey for $key {
            type Distance = RangeInterval;
            fn distance(value: RangeInterval) -> Result<Vec<u8>, BuildError> {
                value.encode($calendar)
            }
        }
    };
}
temporal!(Date, true);
temporal!(LocalTimestamp, true);
temporal!(Timestamp, true);
temporal!(Time, false);

impl<D> FrameBound<D> {
    fn position(&self) -> u8 {
        match self {
            Self::UnboundedPreceding => 0,
            Self::Preceding(_) => 1,
            Self::CurrentRow => 2,
            Self::Following(_) => 3,
            Self::UnboundedFollowing => 4,
        }
    }

    fn encode(
        self,
        bind: impl FnOnce(D) -> Result<Vec<u8>, BuildError>,
    ) -> Result<FrameBound<Vec<u8>>, BuildError> {
        use FrameBound::*;
        Ok(match self {
            UnboundedPreceding => UnboundedPreceding,
            Preceding(n) => Preceding(bind(n)?),
            CurrentRow => CurrentRow,
            Following(n) => Following(bind(n)?),
            UnboundedFollowing => UnboundedFollowing,
        })
    }
}

impl FrameBound<Vec<u8>> {
    fn render(&self, out: &mut Output) -> Result<(), BuildError> {
        match self {
            Self::UnboundedPreceding => out.sql.extend_from_slice(b"UNBOUNDED PRECEDING"),
            Self::CurrentRow => out.sql.extend_from_slice(b"CURRENT ROW"),
            Self::UnboundedFollowing => out.sql.extend_from_slice(b"UNBOUNDED FOLLOWING"),
            Self::Preceding(n) | Self::Following(n) => {
                out.bind(n.clone())?;
                out.sql
                    .extend_from_slice(if matches!(self, Self::Preceding(_)) {
                        b" PRECEDING"
                    } else {
                        b" FOLLOWING"
                    });
            }
        }
        Ok(())
    }
}

#[derive(Clone)]
pub(super) struct Frame {
    mode: FrameMode,
    start: FrameBound<Vec<u8>>,
    end: FrameBound<Vec<u8>>,
}
impl Frame {
    fn new<D>(
        mode: FrameMode,
        start: FrameBound<D>,
        end: FrameBound<D>,
        encode: impl Fn(D) -> Result<Vec<u8>, BuildError>,
    ) -> Result<Self, BuildError> {
        if matches!(start, FrameBound::UnboundedFollowing)
            || matches!(end, FrameBound::UnboundedPreceding)
            || start.position() > end.position()
        {
            return Err(BuildError::WindowFrame);
        }
        Ok(Self {
            mode,
            start: start.encode(&encode)?,
            end: end.encode(encode)?,
        })
    }

    pub(super) fn distance_order(&self) -> bool {
        use FrameBound::*;
        self.mode == FrameMode::Range
            && (matches!(self.start, Preceding(_) | Following(_))
                || matches!(self.end, Preceding(_) | Following(_)))
    }

    pub(super) fn render(
        &self,
        out: &mut Output,
        ordered: bool,
        exclude: FrameExclusion,
    ) -> Result<(), BuildError> {
        if self.mode == FrameMode::Groups && !ordered {
            return Err(BuildError::WindowFrame);
        }
        out.sql.extend_from_slice(match self.mode {
            FrameMode::Rows => b"ROWS BETWEEN ",
            FrameMode::Groups => b"GROUPS BETWEEN ",
            FrameMode::Range => b"RANGE BETWEEN ",
        });
        self.start.render(out)?;
        out.sql.extend_from_slice(b" AND ");
        self.end.render(out)?;
        out.sql.extend_from_slice(match exclude {
            FrameExclusion::NoOthers => b"",
            FrameExclusion::CurrentRow => b" EXCLUDE CURRENT ROW",
            FrameExclusion::Group => b" EXCLUDE GROUP",
            FrameExclusion::Ties => b" EXCLUDE TIES",
        });
        Ok(())
    }
}

impl<M: Model> Window<M> {
    /// Two offsets in the same direction may define an empty frame.
    /// Use range_by for a RANGE frame with distances.
    pub fn frame(
        mut self,
        mode: FrameMode,
        start: FrameBound,
        end: FrameBound,
    ) -> Result<Self, BuildError> {
        self.frame = Some(Frame::new(mode, start, end, |count| {
            if mode == FrameMode::Range {
                return Err(BuildError::WindowFrame);
            }
            Ok(count.to_string().into_bytes())
        })?);
        Ok(self)
    }

    /// Define a RANGE frame and its single order key together. Partition first.
    pub fn range_by<T: RangeKey>(
        mut self,
        field: Column<M, T>,
        order: Order,
        start: FrameBound<T::Distance>,
        end: FrameBound<T::Distance>,
    ) -> Result<Self, BuildError> {
        if !self.orderings.is_empty() {
            return Err(BuildError::WindowFrame);
        }
        self.frame = Some(Frame::new(FrameMode::Range, start, end, T::distance)?);
        self.orderings.push((field.name, order.into()));
        Ok(self)
    }

    /// With no explicit frame, preserve PostgreSQL's default peer-inclusive frame.
    pub fn exclude(mut self, exclusion: FrameExclusion) -> Self {
        if self.frame.is_none() {
            self.frame = Some(Frame {
                mode: FrameMode::Range,
                start: FrameBound::UnboundedPreceding,
                end: FrameBound::CurrentRow,
            });
        }
        self.exclusion = exclusion;
        self
    }
}
