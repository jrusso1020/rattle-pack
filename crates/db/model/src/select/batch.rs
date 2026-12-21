//! Bounded keyset reads. No connection, previous page or OFFSET is retained.
use super::super::CastValue;
use super::{
    BindValue, BuildError, Column, Dialect, FetchError, Id, Model, OptionalColumn, Order,
    Predicate, RawRows, Select, Sort, Text,
};
use std::cmp::Ordering;
use std::ops::{Bound, RangeBounds};

/// A single Id or Uuid column or a tuple of two to eight columns from one model.
/// Choose immutable fields whose combined values are unique in the scope.
/// In tuples, use optional() with explicit NULL ordering for nullable columns.
/// Text keys use bytewise ordering.
pub trait CursorKey<M: Model>:
    private::Key<M, Point = Self::Position, Directions = Self::Direction>
{
    /// Last observed value or tuple of values.
    type Position: Clone;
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
        type Point: Clone;
        type Directions: Copy;
        fn configure(
            &self,
            query: &mut Select<M>,
            directions: Self::Directions,
            batch: bool,
        ) -> Result<(), BuildError>;
        fn read(&self, row: &M) -> Option<Self::Point>;
        fn compare(a: &Self::Point, b: &Self::Point, directions: Self::Directions) -> Ordering;
        fn seek(
            &self,
            point: &Self::Point,
            directions: Self::Directions,
            before: bool,
        ) -> Result<Predicate<M>, BuildError>;
    }
    pub trait Value: BindValue + Clone {
        const BYTEWISE: bool = false;
        fn cmp_key(&self, other: &Self) -> Ordering;
    }
    impl<T: BindValue + Copy + Ord> Value for T {
        fn cmp_key(&self, other: &Self) -> Ordering {
            self.cmp(other)
        }
    }
    impl Value for Text {
        const BYTEWISE: bool = true;
        fn cmp_key(&self, other: &Self) -> Ordering {
            self.as_bytes().cmp(other.as_bytes())
        }
    }

    pub trait Part<M: Model> {
        type Field: Value;
        type Item: Clone;
        const NULLABLE: bool;
        fn column(&self) -> &Column<M, Self::Field>;
        fn value(item: &Self::Item) -> Option<&Self::Field>;
        fn wrap(value: Option<Self::Field>) -> Option<Self::Item>;
        fn decode_part(
            &self,
            row: &super::super::Row<'_>,
            index: usize,
        ) -> Result<Self::Item, super::super::RowError>
        where
            Self::Field: CastValue;

        fn setup(
            &self,
            query: &mut Select<M>,
            direction: Order,
            batch: bool,
        ) -> Result<(), BuildError> {
            let key = self.column();
            if key.nullable != Self::NULLABLE {
                return Err(if key.nullable {
                    BuildError::NullableCursor
                } else {
                    BuildError::NotNullable
                });
            }
            if Self::NULLABLE && direction.nulls_first().is_none() {
                return Err(BuildError::MissingNullOrder);
            }
            if query.orderings.iter().any(|&(name, _)| name == key.name) {
                return Err(BuildError::CursorOrder);
            }
            query.sort_by(
                key,
                Sort {
                    direction,
                    bytewise: Self::Field::BYTEWISE,
                },
            )?;
            if batch && key.reader.is_none() {
                return Err(BuildError::MissingReader);
            }
            Ok(())
        }
        fn read_part(&self, row: &M) -> Option<Self::Item> {
            Self::wrap(self.column().reader?(row).cloned())
        }
        fn cmp_part(a: &Self::Item, b: &Self::Item, order: Order) -> Ordering {
            match (Self::value(a), Self::value(b)) {
                (Some(a), Some(b)) if order.descending() => b.cmp_key(a),
                (Some(a), Some(b)) => a.cmp_key(b),
                (None, None) => Ordering::Equal,
                (a, _) if a.is_none() == (order.nulls_first() == Some(true)) => Ordering::Less,
                _ => Ordering::Greater,
            }
        }
        fn seek_part(
            &self,
            point: &Self::Item,
            order: Order,
            before: bool,
            tail: Option<Predicate<M>>,
        ) -> Result<Predicate<M>, BuildError> {
            let key = self.column();
            // NULL placement is independent of direction. A NULL prefix can
            // still tie, even when no other group lies beyond it.
            let null_beyond = (order.nulls_first() == Some(true)) == before;
            let Some(value) = Self::value(point) else {
                return match (null_beyond, tail) {
                    (true, Some(rest)) => key.is_null().and(rest),
                    (false, Some(rest)) => key.is_not_null().or(key.is_null().and(rest)?),
                    (true, None) => Ok(Predicate::never()),
                    (false, None) => Ok(key.is_not_null()),
                };
            };
            // Inclusive bounds negate this predicate. Map UNKNOWN to a
            // definite boolean before applying NOT.
            let test = |cmp, null_matches| {
                key.cursor_test(
                    value,
                    cmp,
                    Self::Field::BYTEWISE,
                    Self::NULLABLE.then_some(null_matches),
                )
            };
            let strict = test(
                if order.descending() == before {
                    Ordering::Greater
                } else {
                    Ordering::Less
                },
                null_beyond,
            );
            match tail {
                Some(rest) => strict.or(test(Ordering::Equal, false).and(rest)?),
                None => Ok(strict),
            }
        }
    }

    impl<M: Model, T: Value> Part<M> for Column<M, T> {
        type Field = T;
        type Item = T;
        const NULLABLE: bool = false;
        fn column(&self) -> &Column<M, T> {
            self
        }
        fn value(item: &T) -> Option<&T> {
            Some(item)
        }
        fn wrap(value: Option<T>) -> Option<T> {
            value
        }
        fn decode_part(
            &self,
            row: &super::super::Row<'_>,
            index: usize,
        ) -> Result<T, super::super::RowError>
        where
            T: CastValue,
        {
            self.decode_field(row, index)
        }
    }
    impl<M: Model, T: Value> Part<M> for OptionalColumn<M, T> {
        type Field = T;
        type Item = Option<T>;
        const NULLABLE: bool = true;
        fn column(&self) -> &Column<M, T> {
            &self.0
        }
        fn value(item: &Option<T>) -> Option<&T> {
            item.as_ref()
        }
        fn wrap(value: Option<T>) -> Option<Option<T>> {
            Some(value)
        }
        fn decode_part(
            &self,
            row: &super::super::Row<'_>,
            index: usize,
        ) -> Result<Option<T>, super::super::RowError>
        where
            T: CastValue,
        {
            self.0.decode_optional(row, index)
        }
    }
}
use private::Part;

impl<M: Model, T: super::super::AssociationKey> private::Key<M> for Column<M, T> {
    type Point = T;
    type Directions = Order;

    fn configure(
        &self,
        query: &mut Select<M>,
        direction: Order,
        batch: bool,
    ) -> Result<(), BuildError> {
        self.setup(query, direction, batch)
    }
    fn read(&self, row: &M) -> Option<T> {
        self.read_part(row)
    }
    fn compare(a: &T, b: &T, direction: Order) -> Ordering {
        Self::cmp_part(a, b, direction)
    }
    fn seek(&self, point: &T, direction: Order, before: bool) -> Result<Predicate<M>, BuildError> {
        self.seek_part(point, direction, before, None)
    }
}

// Each additional component contributes one equality and one strict comparison.
// Nest the remaining comparison inside the equality branch, preserving the scope.
macro_rules! tuple {
    (@order $i:tt) => { Order };
    (@seek $key:ident $point:ident $order:ident $before:ident $i:tt) => {
        $key.$i.seek_part(&$point.$i, $order.$i, $before,None)
    };
    (@seek $key:ident $point:ident $order:ident $before:ident $i:tt $($tail:tt)+) => {
        $key.$i.seek_part(&$point.$i, $order.$i, $before, Some(tuple!(@seek $key $point $order $before $($tail)+)?))
    };
    ($($t:ident $i:tt),+) => {
        impl<M: Model, $($t: Part<M>),+> DecodeKey<M> for ($($t,)+) where $($t::Field: CastValue),+ {
            fn decode_key(&self, row: &super::Row<'_>, indexes: &[usize]) -> Result<Self::Position, super::RowError> {
                Ok(($(self.$i.decode_part(row,indexes[$i])?,)+))
            }
        }
        impl<M: Model, $($t: Part<M>),+> private::Key<M> for ($($t,)+) {
            type Point = ($($t::Item,)+);
            type Directions = ($(tuple!(@order $i),)+);

            fn configure(&self, query: &mut Select<M>, order: Self::Directions, batch: bool) -> Result<(), BuildError> {
                $(self.$i.setup(query, order.$i, batch)?;)+
                Ok(())
            }
            fn read(&self, row: &M) -> Option<Self::Point> {
                Some(($(self.$i.read_part(row)?,)+))
            }
            fn compare(a: &Self::Point, b: &Self::Point, order: Self::Directions) -> Ordering {
                Ordering::Equal$(.then_with(|| $t::cmp_part(&a.$i,&b.$i,order.$i)))+
            }
            fn seek(&self, point: &Self::Point, order: Self::Directions, before: bool) -> Result<Predicate<M>, BuildError> {
                tuple!(@seek self point order before $($i)+)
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
        if let Some(point) = after.as_ref() {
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
        for (bound, upper) in [(&start, false), (&end, true)] {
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
        if let Some(point) = after.as_ref() {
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
        self.last_seen.clone()
    }

    fn in_range(&self, point: &K::Position) -> bool {
        for (bound, outside) in [
            (&self.start, Ordering::Less),
            (&self.end, Ordering::Greater),
        ] {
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
        let mut last = None;
        for (row, record) in rows.iter().enumerate() {
            let point = self
                .key
                .read(record)
                .ok_or(FetchError::InvalidCursor { row })?;
            if !self.in_range(&point)
                || last
                    .as_ref()
                    .or(self.last_seen.as_ref())
                    .is_some_and(|previous| {
                        K::compare(&point, previous, self.direction) != Ordering::Greater
                    })
            {
                return Err(FetchError::InvalidCursor { row });
            }
            last = Some(point);
        }

        let finished = rows.len() < usize::from(self.query.max_rows());
        if let (false, Some(point)) = (finished, last.as_ref()) {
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
