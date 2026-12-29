//! A bounded SELECT builder. SQL tokens and parameter bytes take separate paths.

use super::{
    fetch_rows, verified, FetchError, FieldCode, Id, Model, PageLimit, Param, RawRows, Row,
    RowError, Text,
};
use std::marker::PhantomData;

mod recursive;
pub use recursive::{AtDepth, Recursive};
mod join;
pub use join::{
    Entity, Inner, Join, JoinPath, JoinedFields, JoinedPage, JoinedPageFields, Left, PathFields,
};
mod preload;
pub use preload::{
    Inverse, Preload, PreloadMany, Siblings, WithChild, WithChildren, WithParent, WithRelations,
};
mod sealed {
    pub trait Sealed {}
}

/// A bounded selection accepted by Database::all and Session::all.
pub trait ReadQuery: sealed::Sealed {
    type Output;

    /// Typed transport hook. Existing query forms retain their legacy checks.
    fn run_typed<E, F>(
        self,
        dialect: Dialect,
        binary: bool,
        mut execute: F,
    ) -> Result<Vec<Self::Output>, FetchError<E>>
    where
        Self: Sized,
        F: FnMut(
            &str,
            &[&[u8]],
            &[super::TransportValue],
            &[super::TransportKind],
            usize,
        ) -> Result<RawRows, E>,
    {
        let _ = binary;
        self.run(dialect, |sql, params, max| {
            execute(sql, params, &[], &[], max)
        })
    }

    /// Execute one statement per populated level with separate parameters and row bounds.
    fn run<E, F>(self, dialect: Dialect, execute: F) -> Result<Vec<Self::Output>, FetchError<E>>
    where
        F: FnMut(&str, &[&[u8]], usize) -> Result<RawRows, E>;
}

/// A selection that can check for a second match before loading associations.
pub trait OptionalQuery: ReadQuery {
    #[doc(hidden)]
    fn run_optional<E, F>(
        self,
        dialect: Dialect,
        execute: F,
    ) -> Result<Option<Self::Output>, FetchError<E>>
    where
        F: FnMut(&str, &[&[u8]], usize) -> Result<RawRows, E>;
}

// Only record reads and ordinary joins can change the result limit this way.
pub trait LookupLimit {
    fn lookup_limit(&mut self, limit: PageLimit);
}

impl<M: Model> LookupLimit for Select<M> {
    fn lookup_limit(&mut self, limit: PageLimit) {
        self.with_limit(limit);
    }
}

impl<Q: SingleQuery + LookupLimit> OptionalQuery for Q {
    fn run_optional<E, F>(
        mut self,
        dialect: Dialect,
        execute: F,
    ) -> Result<Option<Self::Output>, FetchError<E>>
    where
        F: FnMut(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        self.lookup_limit(PageLimit::new(2).unwrap());
        super::database::unique(self.run(dialect, execute)?)
    }
}

/// A sealed read that renders exactly one SELECT without loading other rows.
/// Multi-statement preloads deliberately do not implement this trait.
pub trait SingleQuery: ReadQuery {}

impl<M: Model> SingleQuery for Select<M> {}
impl<S> SingleQuery for Projected<S> where Self: ReadQuery {}
impl<M: Model, P, W> SingleQuery for WindowQuery<M, P, W> where Self: ReadQuery {}
impl<P, R: Model, K> SingleQuery for JoinPath<P, R, K> where Self: ReadQuery {}
impl<P, S> SingleQuery for PathFields<P, S> where Self: ReadQuery {}

impl<M: Model> sealed::Sealed for Select<M> {}
impl<M: Model> ReadQuery for Select<M> {
    type Output = M;
    fn run_typed<E, F>(
        mut self,
        dialect: Dialect,
        binary: bool,
        mut execute: F,
    ) -> Result<Vec<M>, FetchError<E>>
    where
        F: FnMut(
            &str,
            &[&[u8]],
            &[super::TransportValue],
            &[super::TransportKind],
            usize,
        ) -> Result<RawRows, E>,
    {
        if !binary || dialect != Dialect::Sqlite {
            return self.run(dialect, |sql, params, max| {
                execute(sql, params, &[], &[], max)
            });
        }
        self.with_dialect(dialect);
        self.validate_transport_capability(dialect, true, true)?;
        let values = self.transport_values();
        let formats = self
            .table
            .columns
            .iter()
            .map(|name| M::field_transport_kind(name))
            .collect::<Vec<_>>();
        fetch_rows(
            &self.sql(),
            self.bind_values(),
            self.max_rows(),
            |sql, params, max| execute(sql, params, &values, &formats, max),
        )
    }
    fn run<E, F>(mut self, dialect: Dialect, execute: F) -> Result<Vec<M>, FetchError<E>>
    where
        F: FnMut(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        self.with_dialect(dialect);
        self.validate_transport(true)?;
        if dialect == Dialect::Mysql {
            let columns = self
                .table
                .columns
                .iter()
                .map(|n| format!("`{n}`"))
                .collect::<Vec<_>>()
                .join(", ");
            let mut sql = format!(
                "SELECT {columns} FROM `{}`.`{}`",
                self.table.schema, self.table.name
            );
            for (index, filter) in self.filters.iter().enumerate() {
                sql.push_str(if index == 0 { " WHERE " } else { " AND " });
                sql.push_str(&filter.mysql_sql()?);
            }
            for (index, (column, sort)) in self.orderings.iter().enumerate() {
                if sort.bytewise || sort.direction.nulls_first().is_some() {
                    return Err(FetchError::Build(BuildError::UnsupportedDialect));
                }
                sql.push_str(if index == 0 { " ORDER BY " } else { ", " });
                sql.push_str(&format!(
                    "`{column}` {}",
                    if sort.direction.descending() {
                        "DESC"
                    } else {
                        "ASC"
                    }
                ));
            }
            sql.push_str(" LIMIT ?");
            let mut values = self.filter_values();
            values.push(self.limit.get().to_string().into_bytes());
            let params = values.iter().map(|v| v.as_slice()).collect::<Vec<_>>();
            let mut execute = execute;
            let rows =
                execute(&sql, &params, self.limit.get() as usize).map_err(FetchError::Adapter)?;
            return rows
                .iter()
                .enumerate()
                .map(|(index, r)| {
                    M::from_row(r).map_err(|error| FetchError::Decode { row: index, error })
                })
                .collect();
        }
        self.fetch(execute)
    }
}

mod projection;
pub use projection::{
    count_rows, Aggregate, Aggregates, Cte, CtePage, FieldPage, Fields, FrameBound, FrameExclusion,
    FrameMode, GroupBy, GroupedRows, Having, Navigation, OptionalColumn, Over, Pluck, Projected,
    Projection, RangeInterval, Ranking, SetPair, Window, WindowQuery,
};

pub(super) const MAX_COLUMNS: usize = 64;
const MAX_FILTERS: usize = 64;
const MAX_ORDERINGS: usize = 8;
pub(crate) const MAX_FILTER_BINDINGS: usize = 15;

/// A rejected static schema declaration or attempted change to a query.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuildError {
    InvalidIdentifier,
    InvalidFieldType {
        field: &'static str,
    },
    ColumnCount,
    DuplicateColumn,
    /// Independent common table expressions cannot share a name in one query.
    DuplicateCte,
    DuplicatePredicate,
    DuplicateConflictKey {
        row: usize,
    },
    MissingAssignment {
        column: &'static str,
    },
    UnknownColumn,
    ProjectionNullability {
        column: &'static str,
    },
    EmptyFilter,
    /// Scalar subqueries must explicitly select at most one row.
    ScalarLimit,
    /// Maximum traversal depth exceeds 63 edges.
    RecursiveDepth,
    TooManyBindings,
    /// A SELECT accepts at most 64 filter terms, including NULL checks.
    TooManyFilters,
    TooManyOrderings,
    EmptyWrite,
    /// DEFAULT VALUES cannot be combined with a column assignment.
    MixedDefaults,
    DuplicateTimestamp,
    /// An expected version was supplied for a model without a declared lock.
    NoLockVersion,
    /// A write would change a versioned row without checking its declared counter.
    VersionRequired {
        column: &'static str,
    },
    InconsistentBatch {
        row: usize,
    },
    BatchSource,
    LookupSource,
    LookupReplacement,
    OutsidePredicate {
        column: &'static str,
    },
    InvalidBinding,
    InvalidValue {
        column: &'static str,
        code: FieldCode,
    },
    MultipleSources,
    DuplicateConstraint,
    TooManyConstraints,
    NotNullable,
    MissingReader,
    NullableCursor,
    /// A nullable checkpoint needs an explicit NULLS FIRST or NULLS LAST.
    MissingNullOrder,
    CursorOrder,
    /// Invalid window frame or unsupported RANGE offset.
    WindowFrame,
    /// PostgreSQL disallows DISTINCT inside window aggregates.
    WindowDistinct,
    UngroupedOrder,
    DistinctOrder,
    PreloadOrder,
    PageBudget {
        parents: u16,
        children: u16,
    },
    DuplicateCursor,
    JoinSource,
    UnsupportedDialect,
    NullKey,
    PartialKey,
    ProtectedColumn,
    /// An assignment to a database-generated or insert-only field.
    ReadOnly {
        column: &'static str,
    },
}

/// A model's fixed table and projection, in row-decoder order.
pub struct Table<M: Model> {
    pub(super) schema: &'static str,
    pub(super) name: &'static str,
    pub(super) columns: &'static [&'static str],
    pub(super) updated_at: Option<&'static str>,
    model: PhantomData<M>,
}

impl<M: Model> Table<M> {
    pub fn new(
        schema: &'static str,
        name: &'static str,
        columns: &'static [&'static str],
    ) -> Result<Self, BuildError> {
        if !verified::valid_identifier(schema.as_bytes())
            || !verified::valid_identifier(name.as_bytes())
        {
            return Err(BuildError::InvalidIdentifier);
        }
        if columns.is_empty() || columns.len() > MAX_COLUMNS {
            return Err(BuildError::ColumnCount);
        }
        let mut updated_at = None;
        for (index, &column) in columns.iter().enumerate() {
            if !verified::valid_identifier(column.as_bytes()) {
                return Err(BuildError::InvalidIdentifier);
            }
            if columns[..index].contains(&column) {
                return Err(BuildError::DuplicateColumn);
            }
            if M::field_write(column) == super::FieldWrite::UpdatedAt {
                if updated_at.is_some() {
                    return Err(BuildError::DuplicateTimestamp);
                }
                updated_at = Some(column);
            }
        }
        Ok(Self {
            schema,
            name,
            columns,
            updated_at,
            model: PhantomData,
        })
    }
}

type Reader<M, T> = fn(&M) -> Option<&T>;
type Validator<T> = fn(&T) -> Result<(), FieldCode>;

/// A trusted schema declaration with a model and Rust binding type.
///
/// The column must occur in the table's projection. The application declares its
/// binding type to match the column's database type. Modifiers such as
/// [Self::validate_with] return a new column and leave the original unchanged.
#[must_use = "use the returned column to keep its configuration"]
pub struct Column<M: Model, T> {
    pub(super) field: &'static str,
    pub(super) name: &'static str,
    pub(super) nullable: bool,
    pub(super) transport_kind: super::TransportKind,
    pub(super) validate: Option<Validator<T>>,
    pub(super) reader: Option<Reader<M, T>>,
    model: PhantomData<M>,
    value: PhantomData<T>,
}

// Columns hold static metadata and function pointers, never an M or T.
// Keep reusable declarations independent of Clone bounds on stored records.
impl<M: Model, T> Copy for Column<M, T> {}

impl<M: Model, T> Clone for Column<M, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<M: Model, T> Column<M, T> {
    /// Read the original value when editing a record. Generated by model!.
    pub fn read_with(mut self, reader: fn(&M) -> Option<&T>) -> Self {
        self.reader = Some(reader);
        self
    }

    pub(super) fn original<'a>(&self, record: &'a M) -> Result<Option<&'a T>, BuildError> {
        let read = self.reader.ok_or(BuildError::MissingReader)?;
        Ok(read(record))
    }

    /// Also check application constraints before binding an assigned value.
    pub fn validate_with(mut self, validate: fn(&T) -> Result<(), FieldCode>) -> Self {
        self.validate = Some(validate);
        self
    }

    /// Declare that a hand-written column accepts SQL NULL.
    pub fn nullable(mut self) -> Self {
        self.nullable = true;
        self
    }

    pub fn new(name: &'static str) -> Result<Self, BuildError> {
        Self::mapped(name, name)
    }

    /// Associate an application field label with a database column.
    pub fn mapped(field: &'static str, name: &'static str) -> Result<Self, BuildError> {
        Self::mapped_kind(field, name, M::field_transport_kind(name))
    }
    pub(super) fn mapped_kind(
        field: &'static str,
        name: &'static str,
        kind: super::TransportKind,
    ) -> Result<Self, BuildError> {
        if !verified::valid_identifier(name.as_bytes()) {
            return Err(BuildError::InvalidIdentifier);
        }
        Ok(Self {
            name,
            field,
            nullable: false,
            transport_kind: kind,
            validate: None,
            reader: None,
            model: PhantomData,
            value: PhantomData,
        })
    }
}

/// Encode an application value as a separate text binding.
pub trait BindValue {
    fn transport_kind() -> super::TransportKind
    where
        Self: Sized,
    {
        super::TransportKind::Text
    }
    fn to_bind_bytes(&self) -> Vec<u8>;
    /// Additive provenance seam; existing implementations remain text by default.
    /// Builders retain this owned value before explicit legacy lowering.
    fn to_transport_value(&self) -> super::TransportValue {
        super::TransportValue::Text(Some(self.to_bind_bytes()))
    }
}

impl BindValue for Id {
    fn to_bind_bytes(&self) -> Vec<u8> {
        Param::Id(*self).to_bytes()
    }
}

impl BindValue for Text {
    fn to_bind_bytes(&self) -> Vec<u8> {
        Param::Text(self.as_bytes()).to_bytes()
    }
}

impl BindValue for i64 {
    fn to_bind_bytes(&self) -> Vec<u8> {
        Param::Integer(*self).to_bytes()
    }
}

impl BindValue for bool {
    fn to_bind_bytes(&self) -> Vec<u8> {
        Param::Boolean(*self).to_bytes()
    }
}

/// Ordering for a declared column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Asc,
    Desc,
    AscNullsFirst,
    AscNullsLast,
    DescNullsFirst,
    DescNullsLast,
}

impl Order {
    fn descending(self) -> bool {
        matches!(
            self,
            Self::Desc | Self::DescNullsFirst | Self::DescNullsLast
        )
    }

    fn nulls_first(self) -> Option<bool> {
        match self {
            Self::AscNullsFirst | Self::DescNullsFirst => Some(true),
            Self::AscNullsLast | Self::DescNullsLast => Some(false),
            Self::Asc | Self::Desc => None,
        }
    }

    fn reverse(self) -> Self {
        match self {
            Self::Asc => Self::Desc,
            Self::Desc => Self::Asc,
            Self::AscNullsFirst => Self::DescNullsLast,
            Self::AscNullsLast => Self::DescNullsFirst,
            Self::DescNullsFirst => Self::AscNullsLast,
            Self::DescNullsLast => Self::AscNullsFirst,
        }
    }
}

// Keep the collation attached to the ordering as it moves into joins,
// subqueries or projections. Only text cursor fields request byte order.
#[derive(Clone, Copy)]
pub struct Sort {
    direction: Order,
    bytewise: bool,
}

impl From<Order> for Sort {
    fn from(direction: Order) -> Self {
        Self {
            direction,
            bytewise: false,
        }
    }
}

impl Sort {
    fn render(self, sql: &mut Vec<u8>) {
        if self.bytewise {
            sql.extend_from_slice(br#" COLLATE "C""#);
        }
        sql.extend_from_slice(if self.direction.descending() {
            b" DESC"
        } else {
            b" ASC"
        });
        if let Some(first) = self.direction.nulls_first() {
            sql.extend_from_slice(if first {
                b" NULLS FIRST"
            } else {
                b" NULLS LAST"
            });
        }
    }
}

/// Which numbered placeholder syntax the adapter accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialect {
    /// PostgreSQL numbered bindings, starting at `$1`.
    Postgres,
    /// Experimental MySQL; only explicitly rendered capabilities are supported.
    Mysql,
    /// SQLite numbered bindings, starting at `?1`.
    Sqlite,
}

/// A bound text pattern. Only Wildcards gives special meaning to % and _.
/// The escape character (!) and backslashes always match themselves.
#[derive(Clone, Copy)]
pub enum LikePattern<'a> {
    /// Match the entire value literally.
    Literal(&'a Text),
    StartsWith(&'a Text),
    EndsWith(&'a Text),
    Contains(&'a Text),
    /// Match the whole value with % for any sequence and _ for one character.
    Wildcards(&'a Text),
}

impl LikePattern<'_> {
    fn encode(self) -> Result<Vec<u8>, BuildError> {
        let (text, leading, trailing) = match self {
            Self::Literal(v) | Self::Wildcards(v) => (v, false, false),
            Self::StartsWith(v) => (v, false, true),
            Self::EndsWith(v) => (v, true, false),
            Self::Contains(v) => (v, true, true),
        };
        let mut bytes = Vec::new();
        if leading {
            bytes.push(b'%');
        }
        for &b in text.as_bytes() {
            if b == b'!' || (matches!(b, b'%' | b'_') && !matches!(self, Self::Wildcards(_))) {
                bytes.push(b'!');
            }
            bytes.push(b);
            if bytes.len() > 8192 - usize::from(trailing) {
                return Err(BuildError::InvalidBinding);
            }
        }
        if trailing {
            bytes.push(b'%');
        }
        Ok(bytes)
    }
}

mod batch;
pub use batch::{BatchCursor, CursorKey};
mod predicate;
pub use predicate::{Correlation, Predicate, Subquery};

/// Typed filters joined with AND, optional ordering, and a required page limit.
///
/// Criteria use only explicit columns and bound values. A limit binding is
/// appended after every filter binding.
pub struct Select<M: Model> {
    table: Table<M>,
    filters: Vec<Predicate<M>>,
    orderings: Vec<(&'static str, Sort)>,
    limit: PageLimit,
    dialect: Dialect,
}

fn render_orderings(sql: &mut Vec<u8>, orderings: &[(&str, Sort)]) {
    if !orderings.is_empty() {
        sql.extend_from_slice(b" ORDER BY ");
        render_order_terms(sql, orderings);
    }
}

fn render_order_terms(sql: &mut Vec<u8>, orderings: &[(&str, Sort)]) {
    for (index, &(column, order)) in orderings.iter().enumerate() {
        if index != 0 {
            sql.extend_from_slice(b", ");
        }
        quoted(sql, column);
        order.render(sql);
    }
}

impl<M: Model> Select<M> {
    /// Owned typed parameters in bind_values order, including LIMIT.
    pub fn transport_values(&self) -> Vec<super::TransportValue> {
        self.filters
            .iter()
            .flat_map(|p| p.transport_bindings.clone())
            .chain(std::iter::once(
                Param::Limit(self.limit).to_transport_value(),
            ))
            .collect()
    }

    pub(super) fn validate_transport(&self, include_result: bool) -> Result<(), BuildError> {
        self.validate_transport_for(self.dialect, include_result)
    }
    pub(super) fn validate_transport_for(
        &self,
        dialect: Dialect,
        include_result: bool,
    ) -> Result<(), BuildError> {
        if dialect != Dialect::Postgres
            && ((include_result
                && self
                    .table
                    .columns
                    .iter()
                    .any(|name| M::field_transport_kind(name) == super::TransportKind::Binary))
                || self
                    .orderings
                    .iter()
                    .any(|(name, _)| M::field_transport_kind(name) == super::TransportKind::Binary))
        {
            return Err(BuildError::UnsupportedDialect);
        }
        for filter in &self.filters {
            filter.validate_transport(dialect)?;
        }
        Ok(())
    }
    fn validate_transport_capability(
        &self,
        dialect: Dialect,
        include_result: bool,
        binary: bool,
    ) -> Result<(), BuildError> {
        let binary = binary && dialect == Dialect::Sqlite;
        if dialect != Dialect::Postgres
            && !binary
            && ((include_result
                && self
                    .table
                    .columns
                    .iter()
                    .any(|name| M::field_transport_kind(name) == super::TransportKind::Binary))
                || self
                    .orderings
                    .iter()
                    .any(|(name, _)| M::field_transport_kind(name) == super::TransportKind::Binary))
        {
            return Err(BuildError::UnsupportedDialect);
        }
        for filter in &self.filters {
            filter.validate_transport_capability(dialect, binary)?;
        }
        Ok(())
    }

    pub fn new(table: Table<M>, limit: PageLimit) -> Self {
        Self {
            table,
            filters: Vec::new(),
            orderings: Vec::new(),
            limit,
            dialect: Dialect::Postgres,
        }
    }

    pub fn with_limit(&mut self, limit: PageLimit) -> &mut Self {
        self.limit = limit;
        self
    }

    pub fn max_rows(&self) -> u16 {
        self.limit.get()
    }

    pub fn with_dialect(&mut self, dialect: Dialect) -> &mut Self {
        self.dialect = dialect;
        self
    }

    pub fn dialect(&self) -> Dialect {
        self.dialect
    }

    /// Intersect a grouped predicate with all existing and future filters.
    /// Validate the whole group before changing the query.
    pub fn filter(&mut self, predicate: Predicate<M>) -> Result<&mut Self, BuildError> {
        predicate.check_columns(self.table.columns)?;
        self.check_filter_room(predicate.terms, predicate.bindings.len())?;
        self.filters.push(predicate);
        Ok(self)
    }

    fn check_filter_room(&self, terms: usize, bindings: usize) -> Result<(), BuildError> {
        let used_terms: usize = self.filters.iter().map(|p| p.terms).sum();
        if used_terms + terms > MAX_FILTERS {
            return Err(BuildError::TooManyFilters);
        }
        let used = self.filters.iter().map(|p| p.bindings.len()).sum();
        if !verified::fits_filter_slots(used, bindings) {
            return Err(BuildError::TooManyBindings);
        }
        Ok(())
    }

    /// Add an equality criterion.
    pub fn eq<T: BindValue>(
        &mut self,
        column: &Column<M, T>,
        value: &T,
    ) -> Result<&mut Self, BuildError> {
        self.filter(column.eq(value))
    }

    /// Add a strict greater-than criterion, for example a keyset cursor.
    pub fn gt<T: BindValue>(
        &mut self,
        column: &Column<M, T>,
        value: &T,
    ) -> Result<&mut Self, BuildError> {
        self.filter(column.gt(value))
    }

    /// Add a strict less-than criterion, for example a descending cursor.
    pub fn lt<T: BindValue>(
        &mut self,
        column: &Column<M, T>,
        value: &T,
    ) -> Result<&mut Self, BuildError> {
        self.filter(column.lt(value))
    }

    /// Match a text column using LIKE with a bound pattern.
    pub fn like(
        &mut self,
        column: &Column<M, Text>,
        pattern: LikePattern<'_>,
    ) -> Result<&mut Self, BuildError> {
        self.filter(column.like(pattern)?)
    }

    /// Match case-insensitively with PostgreSQL ILIKE under the database locale.
    pub fn ilike(
        &mut self,
        column: &Column<M, Text>,
        pattern: LikePattern<'_>,
    ) -> Result<&mut Self, BuildError> {
        self.filter(column.ilike(pattern)?)
    }

    /// Test for a missing value without consuming a binding.
    pub fn is_null<T>(&mut self, column: &Column<M, T>) -> Result<&mut Self, BuildError> {
        self.filter(column.is_null())
    }

    /// Test for a present value without consuming a binding.
    pub fn is_not_null<T>(&mut self, column: &Column<M, T>) -> Result<&mut Self, BuildError> {
        self.filter(column.is_not_null())
    }

    /// Add an IN criterion using one separate binding per value.
    pub fn where_in<T: BindValue>(
        &mut self,
        column: &Column<M, T>,
        values: &[T],
    ) -> Result<&mut Self, BuildError> {
        self.filter(column.is_in(values)?)
    }

    /// Append an ordering term. Use a unique key as the final term for paging.
    pub fn order_by<T>(
        &mut self,
        column: &Column<M, T>,
        order: Order,
    ) -> Result<&mut Self, BuildError> {
        self.sort_by(column, order.into())
    }

    fn sort_by<T>(&mut self, column: &Column<M, T>, order: Sort) -> Result<&mut Self, BuildError> {
        self.check_column(column.name)?;
        if self.orderings.len() == MAX_ORDERINGS {
            return Err(BuildError::TooManyOrderings);
        }
        self.orderings.push((column.name, order));
        Ok(self)
    }

    fn check_column(&self, column: &str) -> Result<(), BuildError> {
        if self.table.columns.contains(&column) {
            Ok(())
        } else {
            Err(BuildError::UnknownColumn)
        }
    }

    /// Render the SQL. The result contains placeholders and validated identifiers.
    pub fn sql(&self) -> String {
        let mut sql = b"SELECT ".to_vec();
        self.render_columns(&mut sql);
        self.render_page(&mut sql);
        String::from_utf8(sql).expect("SELECT uses ASCII syntax")
    }

    fn render_columns(&self, sql: &mut Vec<u8>) {
        for (index, &column) in self.table.columns.iter().enumerate() {
            if index != 0 {
                sql.extend_from_slice(b", ");
            }
            quoted(sql, column);
        }
    }

    fn render_order(&self, sql: &mut Vec<u8>) {
        render_orderings(sql, &self.orderings);
    }

    fn render_page(&self, sql: &mut Vec<u8>) {
        let number = self.render_source(sql);
        self.render_order(sql);
        sql.extend_from_slice(b" LIMIT ");
        verified::append_placeholder(sql, self.dialect == Dialect::Sqlite, number);
    }

    // All projections share the same scoped FROM and WHERE. Return the
    // next free placeholder so only projections with a LIMIT bind it.
    fn render_source(&self, sql: &mut Vec<u8>) -> u8 {
        self.render_source_from(sql, 1)
    }

    fn render_source_from(&self, sql: &mut Vec<u8>, mut number: u8) -> u8 {
        sql.extend_from_slice(b" FROM ");
        quoted(sql, self.table.schema);
        sql.push(b'.');
        quoted(sql, self.table.name);

        let sqlite = self.dialect == Dialect::Sqlite;
        for (index, filter) in self.filters.iter().enumerate() {
            if index == 0 {
                sql.extend_from_slice(b" WHERE ");
            } else {
                sql.extend_from_slice(b" AND ");
            }
            filter.render(sql, sqlite, &mut number, self.table.name);
        }

        number
    }

    fn filter_values(&self) -> Vec<Vec<u8>> {
        self.filters
            .iter()
            .flat_map(|p| p.bindings.iter().cloned())
            .collect()
    }

    /// Return the filter bindings and final limit in placeholder order.
    pub fn bind_values(&self) -> Vec<Vec<u8>> {
        let mut values = self.filter_values();
        values.push(Param::Limit(self.limit).to_bytes());
        values
    }

    pub(super) fn endpoint<E>(mut self, reverse: bool) -> Result<Self, FetchError<E>> {
        if self.orderings.is_empty() {
            return Err(FetchError::MissingOrder);
        }
        if reverse {
            for (_, sort) in &mut self.orderings {
                sort.direction = sort.direction.reverse();
            }
        }
        self.with_limit(PageLimit::new(1).unwrap());
        Ok(self)
    }

    pub(super) fn fetch_count<E, F>(&self, page: bool, execute: F) -> Result<u64, FetchError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        self.validate_transport(false)?;
        let mut sql = b"SELECT COUNT(*)".to_vec();
        if page {
            sql.extend_from_slice(b" FROM (SELECT 1");
        }
        let number = self.render_source(&mut sql);
        let mut values = self.filter_values();
        if page {
            sql.extend_from_slice(b" LIMIT ");
            verified::append_placeholder(&mut sql, self.dialect == Dialect::Sqlite, number);
            sql.extend_from_slice(b") AS page");
            values.push(Param::Limit(self.limit).to_bytes());
        }
        scalar(sql, values, 1, execute, |row| {
            decode_count(&row, 0, page.then_some(self.max_rows()))
        })
    }

    pub(super) fn fetch_exists<E, F>(&self, execute: F) -> Result<bool, FetchError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        self.fetch_exists_mode(false, execute)
    }

    pub(super) fn fetch_exists_for_write<E, F>(&self, execute: F) -> Result<bool, FetchError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        self.fetch_exists_mode(true, execute)
    }

    fn fetch_exists_mode<E, F>(
        &self,
        current_write_view: bool,
        execute: F,
    ) -> Result<bool, FetchError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        self.validate_transport(false)?;
        if self.dialect == Dialect::Mysql {
            let mut sql = format!(
                "SELECT 1 FROM `{}`.`{}`",
                self.table.schema, self.table.name
            );
            for (index, filter) in self.filters.iter().enumerate() {
                sql.push_str(if index == 0 { " WHERE " } else { " AND " });
                sql.push_str(&filter.mysql_sql()?);
            }
            sql.push_str(if current_write_view {
                " LIMIT 1 FOR UPDATE"
            } else {
                " LIMIT 1"
            });
            let values = self.filter_values();
            let params = values.iter().map(|v| v.as_slice()).collect::<Vec<_>>();
            let rows = execute(&sql, &params, 1).map_err(FetchError::Adapter)?;
            if rows.len() > 1 {
                return Err(FetchError::TooManyRows {
                    limit: 1,
                    actual: rows.len(),
                });
            }
            return Ok(!rows.is_empty());
        }
        let mut sql = b"SELECT EXISTS (SELECT 1".to_vec();
        self.render_source(&mut sql);
        sql.push(b')');
        scalar(sql, self.filter_values(), 1, execute, |row| row.boolean(0))
    }

    /// Pass the generated SELECT, its separate bindings and row cap to the adapter.
    pub fn fetch<E, F>(&self, execute: F) -> Result<Vec<M>, FetchError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        self.validate_transport(true)?;
        let sql = self.sql();
        fetch_rows(&sql, self.bind_values(), self.max_rows(), execute)
    }
}

fn decode_count(row: &Row<'_>, column: usize, limit: Option<u16>) -> Result<u64, RowError> {
    let count = row.i64(column)?;
    if count < 0 || limit.is_some_and(|max| count > i64::from(max)) {
        return Err(RowError::Invalid {
            column,
            code: FieldCode::InvalidValue,
        });
    }
    Ok(count as u64)
}

fn scalar<T, E, F>(
    sql: Vec<u8>,
    values: Vec<Vec<u8>>,
    width: usize,
    execute: F,
    decode: impl FnOnce(Row<'_>) -> Result<T, RowError>,
) -> Result<T, FetchError<E>>
where
    F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
{
    let sql = std::str::from_utf8(&sql).expect("SELECT uses ASCII syntax");
    let params: Vec<_> = values.iter().map(Vec::as_slice).collect();
    let rows = execute(sql, &params, 1).map_err(FetchError::Adapter)?;
    let fields = match rows.as_slice() {
        [fields] => fields,
        [] => return Err(FetchError::MissingScalar),
        _ => {
            return Err(FetchError::TooManyRows {
                limit: 1,
                actual: rows.len(),
            })
        }
    };
    Row::new(fields, width)
        .and_then(decode)
        .map_err(|error| FetchError::Decode { row: 0, error })
}

fn quoted(sql: &mut Vec<u8>, name: &str) {
    let valid = verified::append_identifier(sql, name.as_bytes());
    assert!(valid);
}
