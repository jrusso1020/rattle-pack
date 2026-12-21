//! Typed SELECT lists. Only the closed set of expressions below can emit SQL.
use super::super::{fetch_decoded, CastValue};
use super::{
    quoted, scalar, BuildError, Column, FetchError, FieldCode, Id, Model, RawRows, Row, RowError,
    Select, Text, MAX_COLUMNS,
};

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
pub use group::{GroupBy, GroupedRows, Having};
pub use keys::Pluck;

impl Term {
    fn name(&self) -> Option<&'static str> {
        match self {
            Self::Field(name) | Self::Call(_, name) => Some(name),
            Self::Rows => None,
        }
    }

    fn render(&self, sql: &mut Vec<u8>) {
        match self {
            Self::Field(name) => quoted(sql, name),
            Self::Call(function, name) => {
                sql.extend_from_slice(function);
                quoted(sql, name);
                sql.push(b')');
            }
            Self::Rows => sql.extend_from_slice(b"COUNT(*)"),
        }
    }
}

fn render_list(sql: &mut Vec<u8>, terms: &[Term]) {
    for (index, term) in terms.iter().enumerate() {
        if index > 0 {
            sql.extend_from_slice(b", ");
        }
        term.render(sql);
    }
}

fn render_names(sql: &mut Vec<u8>, names: &[&str]) {
    for (index, name) in names.iter().enumerate() {
        if index > 0 {
            sql.extend_from_slice(b", ");
        }
        quoted(sql, name);
    }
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

/// A nullable field selected as `Option<T>`.
pub struct OptionalColumn<M: Model, T>(Column<M, T>);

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
    fn decode_field(&self, row: &Row<'_>, column: usize) -> Result<T, RowError> {
        self.cast(row.required(column)?)
            .map_err(|err| RowError::Invalid {
                column,
                code: err.code,
            })
    }
    fn decode_optional(&self, row: &Row<'_>, column: usize) -> Result<Option<T>, RowError> {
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

impl<M: Model, T, R> Aggregate<M, T, R> {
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
        self.aggregate(b"COUNT(DISTINCT ")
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

/// The decimal text returned by PostgreSQL AVG(bigint), including its scale.
#[derive(Clone, Debug, PartialEq, Eq)]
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
    /// Parse a signed decimal with optional fractional digits for an AVG comparison.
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

impl<M: Model> Select<M> {
    fn terms<K, P: Projection<M, K>>(&self, fields: &P) -> Result<Vec<Term>, BuildError> {
        let mut terms = Vec::new();
        fields.append(&mut terms)?;
        if terms.len() > MAX_COLUMNS {
            return Err(BuildError::ColumnCount);
        }
        for term in &terms {
            self.check_term(*term)?;
        }
        Ok(terms)
    }

    fn check_term(&self, term: Term) -> Result<(), BuildError> {
        if let Some(name) = term.name() {
            self.check_column(name)?;
        }
        Ok(())
    }

    pub(crate) fn fetch_fields<P: Projection<M, Fields>, E, F>(
        &self,
        fields: P,
        execute: F,
    ) -> Result<Vec<P::Output>, FetchError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        self.project(b"SELECT ".to_vec(), fields, execute)
    }

    fn project<P: Projection<M, Fields>, E, F>(
        &self,
        mut sql: Vec<u8>,
        fields: P,
        execute: F,
    ) -> Result<Vec<P::Output>, FetchError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        let terms = self
            .terms::<Fields, P>(&fields)
            .map_err(FetchError::Build)?;
        render_list(&mut sql, &terms);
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
            .terms::<Aggregates, P>(&fields)
            .map_err(FetchError::Build)?;
        let mut sql = b"SELECT ".to_vec();
        render_list(&mut sql, &terms);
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
