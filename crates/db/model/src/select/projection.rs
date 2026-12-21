//! Typed SELECT lists. Only the closed set of expressions below can emit SQL.
use super::super::database::StreamingSession;
use super::super::{fetch_decoded, CastValue, Date, Decimal, LocalTimestamp, Time, Timestamp};
use super::{
    quoted, scalar, BuildError, Column, FetchError, FieldCode, Id, Model, RawRows, Row, RowError,
    Select, Table, Text, MAX_COLUMNS,
};
use std::ops::ControlFlow;

/// A projection that returns one value per source row.
pub enum Fields {}
/// A projection that returns one value for the entire input.
pub enum Aggregates {}

/// A single expression or a tuple of expressions of the same model and kind.
/// Sealed to keep arbitrary SQL out of generated queries.
pub trait Projection<M: Model, K>: private::Shape<M, K, Value = Self::Output> {
    type Output;
}
impl<M: Model, K, P: private::Shape<M, K>> Projection<M, K> for P {
    type Output = P::Value;
}

mod private {
    use super::*;

    #[derive(Clone, Copy)]
    pub enum Term {
        Field(&'static str),
        Call(&'static [u8], &'static str),
        Rows,
    }

    pub trait Shape<M: Model, K> {
        type Value;
        fn append(&self, terms: &mut Vec<Term>) -> Result<(), BuildError>;
        fn read(
            &self,
            row: &Row<'_>,
            index: &mut usize,
            limit: Option<u16>,
        ) -> Result<Self::Value, RowError>;
    }
}
use private::{Shape, Term};

mod group;
mod keys;
mod set;
mod window;
pub use group::{GroupBy, GroupedRows, Having};
pub use keys::Pluck;
pub use set::{Cte, CtePage, FieldPage, Projected, SetPair};
pub use window::{
    FrameBound, FrameExclusion, FrameMode, Navigation, Over, RangeInterval, Ranking, Window,
    WindowQuery,
};

impl Term {
    fn name(&self) -> Option<&'static str> {
        match self {
            Self::Field(name) | Self::Call(_, name) => Some(name),
            Self::Rows => None,
        }
    }

    fn check(&self, columns: &[&str]) -> Result<(), BuildError> {
        if let Some(name) = self.name() {
            if !columns.contains(&name) {
                return Err(BuildError::UnknownColumn);
            }
        }
        Ok(())
    }

    fn render(&self, sql: &mut Vec<u8>, joined: bool) {
        match self {
            Self::Field(name) => {
                if joined {
                    sql.extend_from_slice(b"l.");
                }
                quoted(sql, name);
            }
            Self::Call(function, name) => {
                sql.extend_from_slice(function);
                if joined {
                    sql.extend_from_slice(b"r.");
                }
                quoted(sql, name);
                sql.push(b')');
            }
            Self::Rows => sql.extend_from_slice(b"COUNT(*)"),
        }
    }
}

fn render_list(sql: &mut Vec<u8>, terms: &[Term], joined: bool) {
    for (index, term) in terms.iter().enumerate() {
        if index > 0 {
            sql.extend_from_slice(b", ");
        }
        term.render(sql, joined);
    }
}

fn render_names(sql: &mut Vec<u8>, names: &[&str]) {
    super::join::fields(sql, b"", names);
}

macro_rules! tuple {
    ($($p:ident $i:tt),+) => {
        impl<M: Model, K, $($p: Shape<M, K>),+> Shape<M, K> for ($($p,)+) {
            type Value = ($($p::Value,)+);
            fn append(&self, terms: &mut Vec<Term>) -> Result<(), BuildError> {
                $(self.$i.append(terms)?;)+
                Ok(())
            }
            fn read(
                &self,
                row: &Row<'_>,
                index: &mut usize,
                limit: Option<u16>,
            ) -> Result<Self::Value, RowError> {
                Ok(($(self.$i.read(row, index, limit)?,)+))
            }
        }
    };
}
tuple!(A 0,B 1);
tuple!(A 0,B 1,C 2);
tuple!(A 0,B 1,C 2,D 3);
tuple!(A 0,B 1,C 2,D 3,E 4);
tuple!(A 0,B 1,C 2,D 3,E 4,F 5);

// A full binding uses the same path layout as a narrow selection.
// This type stays internal so callers cannot supply a different column list.
pub struct Whole<M: Model> {
    columns: &'static [&'static str],
    marker: super::PhantomData<M>,
}

impl<M: Model> Table<M> {
    pub(super) fn whole(&self) -> Whole<M> {
        Whole {
            columns: self.columns,
            marker: super::PhantomData,
        }
    }
}

impl<M: Model> Shape<M, Fields> for Whole<M> {
    type Value = M;
    fn append(&self, terms: &mut Vec<Term>) -> Result<(), BuildError> {
        for &name in self.columns {
            terms.push(Term::Field(name));
        }
        Ok(())
    }
    fn read(&self, row: &Row<'_>, index: &mut usize, _: Option<u16>) -> Result<M, RowError> {
        let start = *index;
        *index += self.columns.len();
        let raw = row
            .fields
            .get(start..*index)
            .ok_or(RowError::MissingColumn { column: start })?;
        M::from_row(raw).map_err(|e| super::join::offset(e, start))
    }
}

/// A nullable field selected as `Option<T>`.
pub struct OptionalColumn<M: Model, T>(pub(super) Column<M, T>);

impl<M: Model, T> Copy for OptionalColumn<M, T> {}
impl<M: Model, T> Clone for OptionalColumn<M, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<M: Model, T> Column<M, T> {
    /// Project a nullable column. Nullability is checked before querying.
    pub fn optional(self) -> OptionalColumn<M, T> {
        OptionalColumn(self)
    }

    fn field_term(&self, terms: &mut Vec<Term>, nullable: bool) -> Result<(), BuildError> {
        if self.nullable != nullable {
            return Err(BuildError::ProjectionNullability { column: self.name });
        }
        terms.push(Term::Field(self.name));
        Ok(())
    }
}

fn next(index: &mut usize) -> usize {
    let column = *index;
    *index += 1;
    column
}

impl<M: Model, T: CastValue> Column<M, T> {
    pub(super) fn decode_field(&self, row: &Row<'_>, column: usize) -> Result<T, RowError> {
        T::decode_bytes(row.required(column)?)
            .and_then(|value| self.validated(value))
            .map_err(|code| RowError::Invalid { column, code })
    }
    pub(super) fn decode_optional(
        &self,
        row: &Row<'_>,
        column: usize,
    ) -> Result<Option<T>, RowError> {
        row.optional(column)?
            .map(|_| self.decode_field(row, column))
            .transpose()
    }
}

impl<M: Model, T: CastValue> Shape<M, Fields> for Column<M, T> {
    type Value = T;
    fn append(&self, terms: &mut Vec<Term>) -> Result<(), BuildError> {
        self.field_term(terms, false)
    }
    fn read(&self, row: &Row<'_>, index: &mut usize, _: Option<u16>) -> Result<T, RowError> {
        self.decode_field(row, next(index))
    }
}
impl<M: Model, T: CastValue> Shape<M, Fields> for OptionalColumn<M, T> {
    type Value = Option<T>;
    fn append(&self, terms: &mut Vec<Term>) -> Result<(), BuildError> {
        self.0.field_term(terms, true)
    }
    fn read(
        &self,
        row: &Row<'_>,
        index: &mut usize,
        _: Option<u16>,
    ) -> Result<Option<T>, RowError> {
        self.0.decode_optional(row, next(index))
    }
}

trait DecodeAggregate<T>: Sized {
    fn decode<M: Model>(
        source: Option<&Column<M, T>>,
        row: &Row<'_>,
        column: usize,
        limit: Option<u16>,
    ) -> Result<Self, RowError>;
}

impl<T> DecodeAggregate<T> for u64 {
    fn decode<M: Model>(
        _: Option<&Column<M, T>>,
        row: &Row<'_>,
        column: usize,
        limit: Option<u16>,
    ) -> Result<Self, RowError> {
        super::decode_count(row, column, limit)
    }
}

impl<T: CastValue> DecodeAggregate<T> for Option<T> {
    fn decode<M: Model>(
        source: Option<&Column<M, T>>,
        row: &Row<'_>,
        column: usize,
        _: Option<u16>,
    ) -> Result<Self, RowError> {
        source
            .ok_or_else(|| invalid(column))?
            .decode_optional(row, column)
    }
}

/// A typed aggregate expression. Construct one with a column method.
pub struct Aggregate<M: Model, T, R> {
    column: Option<Column<M, T>>,
    function: &'static [u8],
    result: super::PhantomData<R>,
}
/// Count every source row, including rows with NULL fields.
pub fn count_rows<M: Model>() -> Aggregate<M, (), u64> {
    Aggregate {
        column: None,
        function: b"COUNT(",
        result: super::PhantomData,
    }
}

const COUNT_DISTINCT: &[u8] = b"COUNT(DISTINCT ";

impl<M: Model, T, R> Aggregate<M, T, R> {
    fn window_term(&self) -> Result<Term, BuildError> {
        if self.function == COUNT_DISTINCT {
            return Err(BuildError::WindowDistinct);
        }
        Ok(self.term())
    }

    fn term(&self) -> Term {
        match &self.column {
            Some(column) => Term::Call(self.function, column.name),
            None => Term::Rows,
        }
    }
}

impl<M: Model, T, R: DecodeAggregate<T>> Shape<M, Aggregates> for Aggregate<M, T, R> {
    type Value = R;
    fn append(&self, terms: &mut Vec<Term>) -> Result<(), BuildError> {
        terms.push(self.term());
        Ok(())
    }
    fn read(&self, row: &Row<'_>, index: &mut usize, limit: Option<u16>) -> Result<R, RowError> {
        R::decode(self.column.as_ref(), row, next(index), limit)
    }
}

fn invalid(column: usize) -> RowError {
    RowError::Invalid {
        column,
        code: FieldCode::InvalidValue,
    }
}

impl<M: Model, T> Column<M, T> {
    fn aggregate<R: DecodeAggregate<T>>(self, function: &'static [u8]) -> Aggregate<M, T, R> {
        Aggregate {
            column: Some(self),
            function,
            result: super::PhantomData,
        }
    }
    /// Count non-NULL values.
    pub fn count(self) -> Aggregate<M, T, u64> {
        self.aggregate(b"COUNT(")
    }
    /// Count different non-NULL values.
    pub fn count_distinct(self) -> Aggregate<M, T, u64> {
        self.aggregate(COUNT_DISTINCT)
    }
}

macro_rules! extrema {
    ($t:ty) => {
        impl<M: Model> Column<M, $t> {
            /// Smallest non-NULL value, or None when there are none.
            pub fn min(self) -> Aggregate<M, $t, Option<$t>> {
                self.aggregate(b"MIN(")
            }
            /// Largest non-NULL value, or None when there are none.
            pub fn max(self) -> Aggregate<M, $t, Option<$t>> {
                self.aggregate(b"MAX(")
            }
        }
    };
}
extrema!(Id);
extrema!(Text);
extrema!(i64);
extrema!(Date);
extrema!(Time);
extrema!(LocalTimestamp);
extrema!(Timestamp);
extrema!(Decimal);

impl<M: Model> Column<M, Decimal> {
    // A derived total or average can be wider or more precise than any
    // single field. Only the decimal decoder applies to these results.
    fn calculation(mut self, function: &'static [u8]) -> Aggregate<M, Decimal, Option<Decimal>> {
        self.validate = None;
        self.aggregate(function)
    }

    /// Exact sum of present values, or None for empty input.
    pub fn sum(self) -> Aggregate<M, Decimal, Option<Decimal>> {
        self.calculation(b"SUM(")
    }

    /// Mean at the precision returned by the database, or None for empty input.
    pub fn avg(self) -> Aggregate<M, Decimal, Option<Decimal>> {
        self.calculation(b"AVG(")
    }
}

impl<M: Model> Column<M, i64> {
    /// Sum non-NULL integers with a checked wide result. Empty input returns None.
    pub fn sum(self) -> Aggregate<M, i64, Option<i128>> {
        self.aggregate(b"SUM(")
    }
    /// Average non-NULL integers without rounding the database result to a float.
    pub fn avg(self) -> Aggregate<M, i64, Option<Decimal>> {
        self.aggregate(b"AVG(")
    }
}

impl DecodeAggregate<i64> for Option<i128> {
    fn decode<M: Model>(
        _: Option<&Column<M, i64>>,
        row: &Row<'_>,
        column: usize,
        _: Option<u16>,
    ) -> Result<Self, RowError> {
        row.optional(column)?
            .map(|bytes| {
                std::str::from_utf8(bytes)
                    .ok()
                    .and_then(|s| s.parse::<i128>().ok())
                    .filter(|n| n.to_string().as_bytes() == bytes)
                    .ok_or_else(|| invalid(column))
            })
            .transpose()
    }
}

impl DecodeAggregate<i64> for Option<Decimal> {
    fn decode<M: Model>(
        _: Option<&Column<M, i64>>,
        row: &Row<'_>,
        column: usize,
        _: Option<u16>,
    ) -> Result<Self, RowError> {
        row.optional(column)?
            .map(|bytes| Decimal::parse(bytes).ok_or_else(|| invalid(column)))
            .transpose()
    }
}

impl<M: Model> Table<M> {
    fn terms<K, P: Projection<M, K>>(&self, fields: &P) -> Result<Vec<Term>, BuildError> {
        Self::terms_for::<K, P>(self.columns, fields)
    }

    fn terms_for<K, P: Projection<M, K>>(
        columns: &[&str],
        fields: &P,
    ) -> Result<Vec<Term>, BuildError> {
        let mut terms = Vec::new();
        fields.append(&mut terms)?;
        if terms.len() > MAX_COLUMNS {
            return Err(BuildError::ColumnCount);
        }
        for term in &terms {
            term.check(columns)?;
        }
        Ok(terms)
    }

    pub(super) fn field_names<P: Projection<M, Fields>>(
        &self,
        fields: &P,
    ) -> Result<Vec<&'static str>, BuildError> {
        Self::field_names_for(self.columns, fields)
    }

    fn field_names_for<P: Projection<M, Fields>>(
        columns: &[&str],
        fields: &P,
    ) -> Result<Vec<&'static str>, BuildError> {
        let mut names = Vec::new();
        for term in Self::terms_for::<Fields, P>(columns, fields)? {
            let name = term.name().expect("field projections only contain columns");
            if names.contains(&name) {
                return Err(BuildError::DuplicateColumn);
            }
            names.push(name);
        }
        Ok(names)
    }
}

impl<M: Model> Select<M> {
    pub(crate) fn whole_projection(&self) -> Whole<M> {
        self.table.whole()
    }

    pub(crate) fn stream_fields<S: StreamingSession, P: Projection<M, Fields>, B>(
        mut self,
        session: &mut S,
        fields: P,
        mut visit: impl FnMut(P::Output) -> ControlFlow<B>,
    ) -> Result<ControlFlow<B>, FetchError<S::Error>> {
        self.with_dialect(session.dialect());
        let terms = self.table.terms::<Fields, P>(&fields)?;
        let mut sql = b"SELECT ".to_vec();
        render_list(&mut sql, &terms, false);
        self.render_source(&mut sql);
        self.render_order(&mut sql);
        let sql = std::str::from_utf8(&sql).expect("SELECT uses ASCII syntax");
        let values = self.filter_values();
        let params: Vec<_> = values.iter().map(Vec::as_slice).collect();
        let mut row = 0;
        // A decode error is a local early exit. Let the driver finish closing
        // the cursor before reporting the failing position to the caller.
        let flow = session
            .stream_select(sql, &params, self.limit, |raw| {
                let decoded = Row::new(&raw, terms.len())
                    .and_then(|record| fields.read(&record, &mut 0, None));
                match decoded {
                    Ok(value) => {
                        row += 1;
                        visit(value).map_break(Ok)
                    }
                    Err(error) => ControlFlow::Break(Err(FetchError::Decode { row, error })),
                }
            })
            .map_err(FetchError::Adapter)?;
        match flow {
            ControlFlow::Continue(()) => Ok(ControlFlow::Continue(())),
            ControlFlow::Break(result) => result.map(ControlFlow::Break),
        }
    }

    pub(crate) fn fetch_fields<P: Projection<M, Fields>, E, F>(
        &self,
        fields: P,
        execute: F,
    ) -> Result<Vec<P::Output>, FetchError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        self.fetch_projected(b"SELECT ".to_vec(), fields, execute)
    }

    fn fetch_projected<P: Projection<M, Fields>, E, F>(
        &self,
        mut sql: Vec<u8>,
        fields: P,
        execute: F,
    ) -> Result<Vec<P::Output>, FetchError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        let terms = self
            .table
            .terms::<Fields, P>(&fields)
            .map_err(FetchError::Build)?;
        render_list(&mut sql, &terms, false);
        self.render_page(&mut sql);
        self.read_projection(&sql, terms.len(), fields, execute)
    }

    fn read_projection<P: Projection<M, Fields>, E, F>(
        &self,
        sql: &[u8],
        width: usize,
        fields: P,
        execute: F,
    ) -> Result<Vec<P::Output>, FetchError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        let sql = std::str::from_utf8(sql).expect("SELECT uses ASCII syntax");
        fetch_decoded(sql, self.bind_values(), self.max_rows(), execute, |raw| {
            fields.read(&Row::new(raw, width)?, &mut 0, None)
        })
    }

    pub(crate) fn fetch_aggregate<P: Projection<M, Aggregates>, E, F>(
        &self,
        fields: P,
        page: bool,
        execute: F,
    ) -> Result<P::Output, FetchError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        let terms = self
            .table
            .terms::<Aggregates, P>(&fields)
            .map_err(FetchError::Build)?;
        let mut sql = b"SELECT ".to_vec();
        render_list(&mut sql, &terms, false);
        let values = if page {
            sql.extend_from_slice(b" FROM (SELECT ");
            // Expose each source name just once, even for MIN(x), MAX(x).
            let mut inputs = Vec::new();
            for name in terms.iter().filter_map(Term::name) {
                if !inputs.contains(&name) {
                    inputs.push(name);
                }
            }
            if inputs.is_empty() {
                sql.push(b'1');
            } else {
                render_names(&mut sql, &inputs);
            }
            self.render_page(&mut sql);
            sql.extend_from_slice(b") AS page");
            self.bind_values()
        } else {
            self.render_source(&mut sql);
            self.filter_values()
        };
        scalar(sql, values, terms.len(), execute, |row| {
            fields.read(&row, &mut 0, page.then_some(self.max_rows()))
        })
    }
}
