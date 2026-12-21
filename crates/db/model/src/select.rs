//! A bounded SELECT builder. SQL tokens and parameter bytes take separate paths.

use super::{
    fetch_rows, verified, FetchError, FieldCode, Id, Model, PageLimit, Param, RawRows, Text,
};
use std::marker::PhantomData;

const MAX_COLUMNS: usize = 64;
const MAX_FILTERS: usize = 64;
const MAX_ORDERINGS: usize = 8;
pub(crate) const MAX_FILTER_BINDINGS: usize = 15;

/// A rejected static schema declaration or attempted change to a query.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuildError {
    InvalidIdentifier,
    ColumnCount,
    DuplicateColumn,
    UnknownColumn,
    EmptyFilter,
    TooManyBindings,
    /// A SELECT accepts at most 64 filter terms, including NULL checks.
    TooManyFilters,
    TooManyOrderings,
    EmptyWrite,
    InvalidValue {
        column: &'static str,
        code: FieldCode,
    },
    MultipleSources,
    NotNullable,
}

/// A model's fixed table and projection, in row-decoder order.
pub struct Table<M: Model> {
    pub(super) schema: &'static str,
    pub(super) name: &'static str,
    pub(super) columns: &'static [&'static str],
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
        for (index, &column) in columns.iter().enumerate() {
            if !verified::valid_identifier(column.as_bytes()) {
                return Err(BuildError::InvalidIdentifier);
            }
            if columns[..index].contains(&column) {
                return Err(BuildError::DuplicateColumn);
            }
        }
        Ok(Self {
            schema,
            name,
            columns,
            model: PhantomData,
        })
    }
}

type Validator<T> = fn(&T) -> Result<(), FieldCode>;

/// A trusted schema declaration with a model and Rust binding type.
///
/// The column must occur in the table's projection. The application declares its
/// binding type to match the column's database type.
pub struct Column<M: Model, T> {
    pub(super) name: &'static str,
    pub(super) nullable: bool,
    pub(super) validate: Option<Validator<T>>,
    model: PhantomData<M>,
    value: PhantomData<T>,
}

impl<M: Model, T> Column<M, T> {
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
        if !verified::valid_identifier(name.as_bytes()) {
            return Err(BuildError::InvalidIdentifier);
        }
        Ok(Self {
            name,
            nullable: false,
            validate: None,
            model: PhantomData,
            value: PhantomData,
        })
    }
}

/// Encode an application value as a separate text binding.
pub trait BindValue {
    fn to_bind_bytes(&self) -> Vec<u8>;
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
}

/// Which numbered placeholder syntax the adapter accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialect {
    /// PostgreSQL numbered bindings, starting at `$1`.
    Postgres,
    /// SQLite numbered bindings, starting at `?1`.
    Sqlite,
}

enum Operator {
    Equal,
    Greater,
    IsNull,
    IsNotNull,
    In,
}

struct Filter {
    column: &'static str,
    op: Operator,
    bindings: Vec<Vec<u8>>,
}

/// Typed filters joined with AND, optional ordering, and a required page limit.
///
/// Criteria use only explicit columns and bound values. A limit binding is
/// appended after every filter binding.
pub struct Select<M: Model> {
    table: Table<M>,
    filters: Vec<Filter>,
    orderings: Vec<(&'static str, Order)>,
    limit: PageLimit,
    dialect: Dialect,
}

impl<M: Model> Select<M> {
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

    /// Add an equality criterion.
    pub fn eq<T: BindValue>(
        &mut self,
        column: &Column<M, T>,
        value: &T,
    ) -> Result<&mut Self, BuildError> {
        self.filter(column, Operator::Equal, std::slice::from_ref(value))
    }

    /// Add a strict greater-than criterion, for example a keyset cursor.
    pub fn gt<T: BindValue>(
        &mut self,
        column: &Column<M, T>,
        value: &T,
    ) -> Result<&mut Self, BuildError> {
        self.filter(column, Operator::Greater, std::slice::from_ref(value))
    }

    /// Test for a missing value without consuming a binding.
    pub fn is_null<T>(&mut self, column: &Column<M, T>) -> Result<&mut Self, BuildError> {
        self.null_filter(column.name, Operator::IsNull)
    }

    /// Test for a present value without consuming a binding.
    pub fn is_not_null<T>(&mut self, column: &Column<M, T>) -> Result<&mut Self, BuildError> {
        self.null_filter(column.name, Operator::IsNotNull)
    }

    /// Add an IN criterion using one separate binding per value.
    pub fn where_in<T: BindValue>(
        &mut self,
        column: &Column<M, T>,
        values: &[T],
    ) -> Result<&mut Self, BuildError> {
        self.filter(column, Operator::In, values)
    }

    /// Append an ordering term. Use a unique key as the final term for paging.
    pub fn order_by<T>(
        &mut self,
        column: &Column<M, T>,
        order: Order,
    ) -> Result<&mut Self, BuildError> {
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

    fn check_filter(&self, column: &str) -> Result<(), BuildError> {
        self.check_column(column)?;
        // A NULL predicate takes no bindings, so limit the term count too.
        if self.filters.len() >= MAX_FILTERS {
            return Err(BuildError::TooManyFilters);
        }
        Ok(())
    }

    fn null_filter(&mut self, column: &'static str, op: Operator) -> Result<&mut Self, BuildError> {
        self.check_filter(column)?;
        self.filters.push(Filter {
            column,
            op,
            bindings: Vec::new(),
        });
        Ok(self)
    }

    fn filter<T: BindValue>(
        &mut self,
        column: &Column<M, T>,
        op: Operator,
        values: &[T],
    ) -> Result<&mut Self, BuildError> {
        self.check_filter(column.name)?;
        if values.is_empty() {
            return Err(BuildError::EmptyFilter);
        }
        let mut used = 0;
        for filter in &self.filters {
            used += filter.bindings.len();
        }
        if !verified::fits_filter_slots(used, values.len()) {
            return Err(BuildError::TooManyBindings);
        }
        let mut bindings = Vec::with_capacity(values.len());
        for value in values {
            bindings.push(value.to_bind_bytes());
        }
        self.filters.push(Filter {
            column: column.name,
            op,
            bindings,
        });
        Ok(self)
    }

    /// Render the SQL. The result contains placeholders and validated identifiers.
    pub fn sql(&self) -> String {
        let mut sql = b"SELECT ".to_vec();
        for (index, &column) in self.table.columns.iter().enumerate() {
            if index != 0 {
                sql.extend_from_slice(b", ");
            }
            quoted(&mut sql, column);
        }
        sql.extend_from_slice(b" FROM ");
        quoted(&mut sql, self.table.schema);
        sql.push(b'.');
        quoted(&mut sql, self.table.name);

        let mut number = 1u8;
        let sqlite = self.dialect == Dialect::Sqlite;
        for (index, filter) in self.filters.iter().enumerate() {
            if index == 0 {
                sql.extend_from_slice(b" WHERE ");
            } else {
                sql.extend_from_slice(b" AND ");
            }
            quoted(&mut sql, filter.column);
            match filter.op {
                Operator::Equal => sql.extend_from_slice(b" = "),
                Operator::IsNull => sql.extend_from_slice(b" IS NULL"),
                Operator::IsNotNull => sql.extend_from_slice(b" IS NOT NULL"),
                Operator::Greater => sql.extend_from_slice(b" > "),
                Operator::In => sql.extend_from_slice(b" IN ("),
            }
            for slot in 0..filter.bindings.len() {
                if slot != 0 {
                    sql.extend_from_slice(b", ");
                }
                verified::append_placeholder(&mut sql, sqlite, number);
                number += 1;
            }
            if let Operator::In = filter.op {
                sql.push(b')');
            }
        }

        for (index, &(column, order)) in self.orderings.iter().enumerate() {
            if index == 0 {
                sql.extend_from_slice(b" ORDER BY ");
            } else {
                sql.extend_from_slice(b", ");
            }
            quoted(&mut sql, column);
            match order {
                Order::Asc => sql.extend_from_slice(b" ASC"),
                Order::Desc => sql.extend_from_slice(b" DESC"),
            }
        }
        sql.extend_from_slice(b" LIMIT ");
        verified::append_placeholder(&mut sql, sqlite, number);
        String::from_utf8(sql).expect("SELECT uses ASCII syntax")
    }

    /// Return the filter bindings and final limit in placeholder order.
    pub fn bind_values(&self) -> Vec<Vec<u8>> {
        let mut values = Vec::new();
        for filter in &self.filters {
            for value in &filter.bindings {
                values.push(value.clone());
            }
        }
        values.push(Param::Limit(self.limit).to_bytes());
        values
    }

    /// Pass the generated SELECT, its separate bindings and row cap to the adapter.
    pub fn fetch<E, F>(&self, execute: F) -> Result<Vec<M>, FetchError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        let sql = self.sql();
        fetch_rows(&sql, self.bind_values(), self.max_rows(), execute)
    }
}

fn quoted(sql: &mut Vec<u8>, name: &str) {
    let valid = verified::append_identifier(sql, name.as_bytes());
    assert!(valid);
}
