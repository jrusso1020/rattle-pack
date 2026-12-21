//! PostgreSQL window calculations on filtered rows, before the final page limit.
use super::super::{
    render_order_terms, sealed, verified, Dialect, Order, PageLimit, PhantomData, ReadQuery,
    MAX_ORDERINGS,
};
use super::{
    fetch_decoded, invalid, next, render_list, render_names, Aggregate, BuildError, Column,
    DecodeAggregate, FetchError, Fields, Model, Projection, RawRows, Row, RowError, Select,
    MAX_COLUMNS,
};

/// ROWS counts individual rows. GROUPS counts peer groups. RANGE here accepts
/// current and unbounded boundaries without type-specific distance arithmetic.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FrameMode {
    Rows,
    Groups,
    Range,
}

/// Inclusive bounds relative to the current row or peer group.
#[derive(Clone, Copy)]
pub enum FrameBound {
    UnboundedPreceding,
    Preceding(u16),
    CurrentRow,
    Following(u16),
    UnboundedFollowing,
}

impl FrameBound {
    fn position(self) -> u8 {
        match self {
            Self::UnboundedPreceding => 0,
            Self::Preceding(_) => 1,
            Self::CurrentRow => 2,
            Self::Following(_) => 3,
            Self::UnboundedFollowing => 4,
        }
    }

    fn render(self, out: &mut Output) {
        match self {
            Self::UnboundedPreceding => out.sql.extend_from_slice(b"UNBOUNDED PRECEDING"),
            Self::CurrentRow => out.sql.extend_from_slice(b"CURRENT ROW"),
            Self::UnboundedFollowing => out.sql.extend_from_slice(b"UNBOUNDED FOLLOWING"),
            Self::Preceding(n) | Self::Following(n) => {
                out.bindings.push(n.to_string().into_bytes());
                verified::append_placeholder(&mut out.sql, false, out.bindings.len() as u8);
                out.sql
                    .extend_from_slice(if matches!(self, Self::Preceding(_)) {
                        b" PRECEDING"
                    } else {
                        b" FOLLOWING"
                    });
            }
        }
    }
}

/// A reusable, model-specific OVER clause. Its ordering is independent of the page.
#[must_use]
pub struct Window<M: Model> {
    partitions: Vec<&'static str>,
    orderings: Vec<(&'static str, Order)>,
    frame: Option<(FrameMode, FrameBound, FrameBound)>,
    model: PhantomData<M>,
}

// A report can leave the function that assembled its window definitions.
impl<M: Model> Clone for Window<M> {
    fn clone(&self) -> Self {
        Self {
            partitions: self.partitions.clone(),
            orderings: self.orderings.clone(),
            frame: self.frame,
            model: PhantomData,
        }
    }
}

impl<M: Model> Default for Window<M> {
    fn default() -> Self {
        Self::new()
    }
}

impl<M: Model> Window<M> {
    /// Start with the entire filtered input as one partition.
    pub fn new() -> Self {
        Self {
            partitions: Vec::new(),
            orderings: Vec::new(),
            frame: None,
            model: PhantomData,
        }
    }

    pub fn partition_by<T>(mut self, field: Column<M, T>) -> Result<Self, BuildError> {
        if self.partitions.contains(&field.name) {
            return Err(BuildError::DuplicateColumn);
        }
        if self.partitions.len() == MAX_COLUMNS {
            return Err(BuildError::ColumnCount);
        }
        self.partitions.push(field.name);
        Ok(self)
    }

    pub fn order_by<T>(
        mut self,
        field: Column<M, T>,
        direction: Order,
    ) -> Result<Self, BuildError> {
        if self.orderings.len() == MAX_ORDERINGS {
            return Err(BuildError::TooManyOrderings);
        }
        self.orderings.push((field.name, direction));
        Ok(self)
    }

    /// Without a frame PostgreSQL includes all peers of the current row.
    /// Two offsets in the same direction may define an empty frame.
    pub fn frame(
        mut self,
        mode: FrameMode,
        start: FrameBound,
        end: FrameBound,
    ) -> Result<Self, BuildError> {
        use FrameBound::*;
        if matches!(start, UnboundedFollowing)
            || matches!(end, UnboundedPreceding)
            || start.position() > end.position()
            || (mode == FrameMode::Range
                && [start, end]
                    .iter()
                    .any(|b| matches!(b, Preceding(_) | Following(_))))
        {
            return Err(BuildError::WindowFrame);
        }
        self.frame = Some((mode, start, end));
        Ok(self)
    }

    /// Number individual rows from one within each partition.
    pub fn row_number(&self) -> Over<M, Ranking> {
        self.ranking(b"ROW_NUMBER()")
    }
    /// Tied rows share their first row number.
    pub fn rank(&self) -> Over<M, Ranking> {
        self.ranking(b"RANK()")
    }
    /// Tied rows share a rank and the next group has no gap.
    pub fn dense_rank(&self) -> Over<M, Ranking> {
        self.ranking(b"DENSE_RANK()")
    }

    fn ranking(&self, name: &'static [u8]) -> Over<M, Ranking> {
        Over {
            window: self.clone(),
            function: Ranking(name),
        }
    }

    /// Evaluate an aggregate over the frame of each output row.
    pub fn over<T, R>(&self, aggregate: Aggregate<M, T, R>) -> Over<M, Aggregate<M, T, R>> {
        Over {
            window: self.clone(),
            function: aggregate,
        }
    }

    fn render(&self, out: &mut Output) -> Result<(), BuildError> {
        if self
            .partitions
            .iter()
            .chain(self.orderings.iter().map(|(name, _)| name))
            .any(|name| !out.columns.contains(name))
        {
            return Err(BuildError::UnknownColumn);
        }
        out.sql.extend_from_slice(b" OVER (");
        if !self.partitions.is_empty() {
            out.sql.extend_from_slice(b"PARTITION BY ");
            render_names(&mut out.sql, &self.partitions);
        }
        if !self.orderings.is_empty() {
            if !self.partitions.is_empty() {
                out.sql.push(b' ');
            }
            out.sql.extend_from_slice(b"ORDER BY ");
            render_order_terms(&mut out.sql, &self.orderings);
        }
        if let Some((mode, start, end)) = self.frame {
            if mode == FrameMode::Groups && self.orderings.is_empty() {
                return Err(BuildError::WindowFrame);
            }
            if !self.orderings.is_empty() || !self.partitions.is_empty() {
                out.sql.push(b' ');
            }
            out.sql.extend_from_slice(match mode {
                FrameMode::Rows => b"ROWS BETWEEN ",
                FrameMode::Groups => b"GROUPS BETWEEN ",
                FrameMode::Range => b"RANGE BETWEEN ",
            });
            start.render(out);
            out.sql.extend_from_slice(b" AND ");
            end.render(out);
        }
        // A model field called rank or sum must still sort by its source value.
        out.sql
            .extend_from_slice(format!(r#") AS "pack.window.{}""#, out.width).as_bytes());
        Ok(())
    }
}

/// A ranking function chosen on a Window.
pub struct Ranking(&'static [u8]);

/// A window function and its frame.
#[must_use]
pub struct Over<M: Model, F> {
    window: Window<M>,
    function: F,
}

// Only checked window expressions can extend the SELECT list.
pub struct Output {
    sql: Vec<u8>,
    bindings: Vec<Vec<u8>>,
    columns: &'static [&'static str],
    width: usize,
}

impl Output {
    fn begin_value(&mut self) -> Result<(), BuildError> {
        if self.width == MAX_COLUMNS {
            return Err(BuildError::ColumnCount);
        }
        self.width += 1;
        self.sql.extend_from_slice(b", ");
        Ok(())
    }
}

pub trait Values<M: Model> {
    type Value;
    fn append(&self, out: &mut Output) -> Result<(), BuildError>;
    fn read(&self, row: &Row<'_>, index: &mut usize) -> Result<Self::Value, RowError>;
}

impl<M: Model> Values<M> for Over<M, Ranking> {
    type Value = u64;
    fn append(&self, out: &mut Output) -> Result<(), BuildError> {
        out.begin_value()?;
        out.sql.extend_from_slice(self.function.0);
        self.window.render(out)
    }
    fn read(&self, row: &Row<'_>, index: &mut usize) -> Result<u64, RowError> {
        let column = next(index);
        let value = row.i64(column)?;
        if value < 1 {
            return Err(invalid(column));
        }
        Ok(value as u64)
    }
}

impl<M: Model, T, R: DecodeAggregate<T>> Values<M> for Over<M, Aggregate<M, T, R>> {
    type Value = R;
    fn append(&self, out: &mut Output) -> Result<(), BuildError> {
        let term = self.function.window_term()?;
        term.check(out.columns)?;
        out.begin_value()?;
        term.render(&mut out.sql, false);
        self.window.render(out)
    }
    fn read(&self, row: &Row<'_>, index: &mut usize) -> Result<R, RowError> {
        R::decode(self.function.column.as_ref(), row, next(index), None)
    }
}

macro_rules! values {
    ($($p:ident $i:tt),+) => {
        impl<M: Model, $($p: Values<M>),+> Values<M> for ($($p,)+) {
            type Value = ($($p::Value,)+);
            fn append(&self, out: &mut Output) -> Result<(), BuildError> {
                $(self.$i.append(out)?;)+
                Ok(())
            }
            fn read(&self, row: &Row<'_>, index: &mut usize) -> Result<Self::Value, RowError> {
                Ok(($(self.$i.read(row,index)?,)+))
            }
        }
    }
}
values!(A 0,B 1);
values!(A 0,B 1,C 2);
values!(A 0,B 1,C 2,D 3);
values!(A 0,B 1,C 2,D 3,E 4);
values!(A 0,B 1,C 2,D 3,E 4,F 5);

/// Read ordinary fields and window values as a pair using Database::all or Session::all.
#[must_use]
pub struct WindowQuery<M: Model, P, W> {
    fields: P,
    values: W,
    out: Output,
    limit: PageLimit,
    model: PhantomData<M>,
}

impl<M: Model> Select<M> {
    /// Compute windows after filters and before the final ordering and limit.
    pub fn window<P: Projection<M, Fields>, W: Values<M>>(
        mut self,
        fields: P,
        values: W,
    ) -> Result<WindowQuery<M, P, W>, BuildError> {
        let terms = self.table.terms::<Fields, P>(&fields)?;
        let mut out = Output {
            sql: b"SELECT ".to_vec(),
            bindings: Vec::new(),
            columns: self.table.columns,
            width: terms.len(),
        };
        render_list(&mut out.sql, &terms, false);
        values.append(&mut out)?;
        self.check_filter_room(0, out.bindings.len())?;
        self.with_dialect(Dialect::Postgres);
        let next = self.render_source_from(&mut out.sql, out.bindings.len() as u8 + 1);
        self.render_order(&mut out.sql);
        out.sql.extend_from_slice(b" LIMIT ");
        verified::append_placeholder(&mut out.sql, false, next);
        out.bindings.extend(self.bind_values());
        Ok(WindowQuery {
            fields,
            values,
            out,
            limit: self.limit,
            model: PhantomData,
        })
    }
}

impl<M: Model, P, W> sealed::Sealed for WindowQuery<M, P, W> {}
impl<M: Model, P: Projection<M, Fields>, W: Values<M>> ReadQuery for WindowQuery<M, P, W> {
    type Output = (P::Output, W::Value);
    fn run<E, F>(self, dialect: Dialect, execute: F) -> Result<Vec<Self::Output>, FetchError<E>>
    where
        F: FnMut(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        if dialect != Dialect::Postgres {
            return Err(FetchError::Build(BuildError::UnsupportedDialect));
        }
        let sql = std::str::from_utf8(&self.out.sql).expect("windows use ASCII syntax");
        fetch_decoded(sql, self.out.bindings, self.limit.get(), execute, |raw| {
            let row = Row::new(raw, self.out.width)?;
            let mut index = 0;
            Ok((
                self.fields.read(&row, &mut index, None)?,
                self.values.read(&row, &mut index)?,
            ))
        })
    }
}
