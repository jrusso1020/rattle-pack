//! Bounded keyset reads. No connection, previous page or OFFSET is retained.
use super::{
    BindValue, BuildError, Column, Dialect, FetchError, Id, Model, Order, Predicate, RawRows,
    Select,
};
use std::cmp::Ordering;
use std::ops::{Bound, RangeBounds};

/// A single Id or Uuid column or a tuple of two to eight columns from one model.
/// Choose immutable non-null fields whose combined values are unique in the scope.
pub trait CursorKey<M: Model>:
    private::Key<M, Point = Self::Position, Directions = Self::Direction>
{
    /// Last observed value or tuple of values.
    type Position: Copy;
    /// One ordering per column, in key order.
    type Direction: Copy;
}
impl<M: Model, K: private::Key<M>> CursorKey<M> for K {
    type Position = K::Point;
    type Direction = K::Directions;
}

// Joined pages can project away cursor columns. Decode them by absolute
// position, independently of the fields returned to the caller.
pub trait DecodeKey<M: Model>: CursorKey<M> {
    fn decode_key(
        &self,
        row: &super::Row<'_>,
        indexes: &[usize],
    ) -> Result<Self::Position, super::RowError>;
}
impl<M: Model, T: super::super::AssociationKey + super::super::CastValue> DecodeKey<M>
    for Column<M, T>
{
    fn decode_key(&self, row: &super::Row<'_>, indexes: &[usize]) -> Result<T, super::RowError> {
        self.decode_field(row, indexes[0])
    }
}

mod private {
    use super::*;

    pub trait Key<M: Model> {
        type Point: Copy;
        type Directions: Copy;
        fn configure(
            &self,
            query: &mut Select<M>,
            directions: Self::Directions,
            batch: bool,
        ) -> Result<(), BuildError>;
        fn read(&self, row: &M) -> Option<Self::Point>;
        fn compare(a: Self::Point, b: Self::Point, directions: Self::Directions) -> Ordering;
        fn seek(
            &self,
            point: Self::Point,
            directions: Self::Directions,
            before: bool,
        ) -> Result<Predicate<M>, BuildError>;
    }
}

fn configure<M: Model, T>(
    query: &mut Select<M>,
    key: &Column<M, T>,
    direction: Order,
    batch: bool,
) -> Result<(), BuildError> {
    if key.nullable {
        return Err(BuildError::NullableCursor);
    }
    if query.orderings.iter().any(|&(name, _)| name == key.name) {
        return Err(BuildError::CursorOrder);
    }
    query.order_by(key, direction)?;
    if batch && key.reader.is_none() {
        return Err(BuildError::MissingReader);
    }
    Ok(())
}

fn compare<T: Ord>(a: T, b: T, direction: Order) -> Ordering {
    match direction {
        Order::Asc => a.cmp(&b),
        Order::Desc => b.cmp(&a),
    }
}

fn strict<M: Model, T: BindValue>(
    key: &Column<M, T>,
    value: T,
    direction: Order,
    before: bool,
) -> Predicate<M> {
    match (direction, before) {
        (Order::Asc, false) | (Order::Desc, true) => key.gt(&value),
        _ => key.lt(&value),
    }
}

impl<M: Model, T: super::super::AssociationKey> private::Key<M> for Column<M, T> {
    type Point = T;
    type Directions = Order;

    fn configure(
        &self,
        query: &mut Select<M>,
        direction: Order,
        batch: bool,
    ) -> Result<(), BuildError> {
        configure(query, self, direction, batch)
    }
    fn read(&self, row: &M) -> Option<T> {
        self.reader?(row).copied()
    }
    fn compare(a: T, b: T, direction: Order) -> Ordering {
        compare(a, b, direction)
    }
    fn seek(&self, point: T, direction: Order, before: bool) -> Result<Predicate<M>, BuildError> {
        Ok(strict(self, point, direction, before))
    }
}

// Each additional component contributes one equality and one strict comparison.
// Nest the remaining comparison inside the equality branch, preserving the scope.
macro_rules! tuple {
    (@order $i:tt) => { Order };
    (@seek $key:ident $point:ident $order:ident $before:ident $i:tt) => {
        strict(&$key.$i, $point.$i, $order.$i, $before)
    };
    (@seek $key:ident $point:ident $order:ident $before:ident $i:tt $($tail:tt)+) => {
        strict(&$key.$i, $point.$i, $order.$i, $before).or(
            $key.$i.eq(&$point.$i).and(tuple!(@seek $key $point $order $before $($tail)+))?
        )?
    };
    ($($t:ident $i:tt),+) => {
        impl<M: Model, $($t: BindValue + Copy + Ord + super::super::CastValue),+> DecodeKey<M> for ($(Column<M, $t>,)+) {
            fn decode_key(&self, row: &super::Row<'_>, indexes: &[usize]) -> Result<Self::Position, super::RowError> {
                Ok(($(self.$i.decode_field(row,indexes[$i])?,)+))
            }
        }
        impl<M: Model, $($t: BindValue + Copy + Ord),+> private::Key<M> for ($(Column<M, $t>,)+) {
            type Point = ($($t,)+);
            type Directions = ($(tuple!(@order $i),)+);

            fn configure(&self, query: &mut Select<M>, order: Self::Directions, batch: bool) -> Result<(), BuildError> {
                $(configure(query, &self.$i, order.$i, batch)?;)+
                Ok(())
            }
            fn read(&self, row: &M) -> Option<Self::Point> {
                Some(($(self.$i.reader?(row).copied()?,)+))
            }
            fn compare(a: Self::Point, b: Self::Point, order: Self::Directions) -> Ordering {
                Ordering::Equal$(.then_with(|| compare(a.$i, b.$i, order.$i)))+
            }
            fn seek(&self, point: Self::Point, order: Self::Directions, before: bool) -> Result<Predicate<M>, BuildError> {
                Ok(tuple!(@seek self point order before $($i)+))
            }
        }
    };
}
tuple!(A 0, B 1);
tuple!(A 0, B 1, C 2);
tuple!(A 0, B 1, C 2, D 3);
tuple!(A 0, B 1, C 2, D 3, E 4);
tuple!(A 0, B 1, C 2, D 3, E 4, F 5);
tuple!(A 0, B 1, C 2, D 3, E 4, F 5, G 6);
tuple!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7);

/// A bounded scan. Use Database::next_batch or Session::next_batch for each page.
#[must_use]
pub struct BatchCursor<M: Model, K: CursorKey<M> = Column<M, Id>> {
    query: Select<M>,
    key: K,
    direction: K::Direction,
    start: Bound<K::Position>,
    end: Bound<K::Position>,
    last_seen: Option<K::Position>,
    finished: bool,
}

impl<M: Model> Select<M> {
    /// Read one page strictly beyond the supplied position in traversal order.
    /// Start with an unordered selection. Choose a stable key unique in the scope.
    pub fn page_by<K: CursorKey<M>>(
        mut self,
        key: K,
        direction: K::Direction,
        after: Option<K::Position>,
    ) -> Result<Self, BuildError> {
        if !self.orderings.is_empty() {
            return Err(BuildError::CursorOrder);
        }
        key.configure(&mut self, direction, false)?;
        if let Some(point) = after {
            self.filter(key.seek(point, direction, false)?)?;
        }
        Ok(self)
    }

    /// Use this selection's limit as the batch size. Reserve room for continuation.
    pub fn batches<K: CursorKey<M>>(
        self,
        key: K,
        direction: K::Direction,
        after: Option<K::Position>,
    ) -> Result<BatchCursor<M, K>, BuildError> {
        self.batches_in(key, direction, .., after)
    }

    /// Restrict a scan to a range in traversal order. With descending keys,
    /// the higher value comes first. The checkpoint is always exclusive.
    pub fn batches_in<K: CursorKey<M>>(
        mut self,
        key: K,
        direction: K::Direction,
        range: impl RangeBounds<K::Position>,
        after: Option<K::Position>,
    ) -> Result<BatchCursor<M, K>, BuildError> {
        if !self.orderings.is_empty() {
            return Err(BuildError::CursorOrder);
        }
        key.configure(&mut self, direction, true)?;
        let start = range.start_bound().cloned();
        let end = range.end_bound().cloned();
        for (bound, upper) in [(start, false), (end, true)] {
            match bound {
                Bound::Included(point) => {
                    self.filter(key.seek(point, direction, !upper)?.negate())?
                }
                Bound::Excluded(point) => self.filter(key.seek(point, direction, upper)?)?,
                Bound::Unbounded => continue,
            };
        }
        // One strict comparison per ordering and one equality per prefix.
        let slots = 2 * self.orderings.len() - 1;
        self.check_filter_room(slots, slots)?;
        if let Some(point) = after {
            self.filter(key.seek(point, direction, false)?)?;
        }
        Ok(BatchCursor {
            query: self,
            key,
            direction,
            start,
            end,
            last_seen: after,
            finished: false,
        })
    }
}

impl<M: Model, K: CursorKey<M>> BatchCursor<M, K> {
    /// The exclusive resume point. Persist this only after processing the entire page.
    pub fn last_seen(&self) -> Option<K::Position> {
        self.last_seen
    }

    fn in_range(&self, point: K::Position) -> bool {
        for (bound, outside) in [(self.start, Ordering::Less), (self.end, Ordering::Greater)] {
            let valid = match bound {
                Bound::Included(edge) => K::compare(point, edge, self.direction) != outside,
                Bound::Excluded(edge) => {
                    K::compare(point, edge, self.direction) == outside.reverse()
                }
                Bound::Unbounded => true,
            };
            if !valid {
                return false;
            }
        }
        true
    }

    pub(crate) fn fetch<E, F>(
        &mut self,
        dialect: Dialect,
        execute: F,
    ) -> Result<Option<Vec<M>>, FetchError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        if self.finished {
            return Ok(None);
        }
        let rows = self.query.with_dialect(dialect).fetch(execute)?;
        if rows.is_empty() {
            self.finished = true;
            return Ok(None);
        }
        let mut last = self.last_seen;
        for (row, record) in rows.iter().enumerate() {
            let point = self
                .key
                .read(record)
                .ok_or(FetchError::InvalidCursor { row })?;
            if !self.in_range(point)
                || last.is_some_and(|previous| {
                    K::compare(point, previous, self.direction) != Ordering::Greater
                })
            {
                return Err(FetchError::InvalidCursor { row });
            }
            last = Some(point);
        }

        let finished = rows.len() < usize::from(self.query.max_rows());
        if let (false, Some(point)) = (finished, last) {
            let next = self
                .key
                .seek(point, self.direction, false)
                .map_err(FetchError::Build)?;
            // Only the final predicate changes. Range bounds and scope remain fixed.
            if self.last_seen.is_some() {
                self.query.filters.pop();
            }
            self.query.filters.push(next);
        }
        self.finished = finished;
        self.last_seen = last;
        Ok(Some(rows))
    }
}
