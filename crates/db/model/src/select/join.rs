//! One association per query. Both sides use their complete model projection.
use super::super::{fetch_decoded, JoinKeys};
use super::{
    quoted, verified, BuildError, Column, Dialect, FetchError, FieldCode, Model, Order, Param,
    PhantomData, Predicate, RawRows, Row, RowError, Select, Table, MAX_COLUMNS, MAX_ORDERINGS,
};

/// A model with a declared table, supplied automatically by model!.
pub trait Entity: Model {
    fn table() -> Result<Table<Self>, BuildError>;
}

mod sealed {
    pub trait Sealed {}
}

/// A bounded selection accepted by Database::all and Session::all.
pub trait ReadQuery: sealed::Sealed {
    type Output;

    /// Execute through a driver with separate SQL, parameters and row bound.
    fn run<E, F>(self, dialect: Dialect, execute: F) -> Result<Vec<Self::Output>, FetchError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>;
}

impl<M: Model> sealed::Sealed for Select<M> {}
impl<M: Model> ReadQuery for Select<M> {
    type Output = M;
    fn run<E, F>(mut self, dialect: Dialect, execute: F) -> Result<Vec<M>, FetchError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        self.with_dialect(dialect);
        self.fetch(execute)
    }
}

/// Both records must be present.
pub enum Inner {}
/// Preserve the left record when the right side has no match.
pub enum Left {}

/// An association join bounded by the original selection's row limit.
#[must_use]
pub struct Join<L: Model, R: Model, Kind> {
    source: Select<L>,
    target: Table<R>,
    left_key: usize,
    right_key: usize,
    conditions: Vec<Predicate<R>>,
    orderings: Vec<(&'static str, Order)>,
    kind: PhantomData<Kind>,
}

impl<L: Model> Select<L> {
    /// Return one pair for each matching row.
    pub fn inner_join<R: Entity>(
        self,
        relation: impl Into<JoinKeys<L, R>>,
    ) -> Result<Join<L, R, Inner>, BuildError> {
        Join::new(self, relation.into())
    }

    /// Return matching pairs and one (left, None) for each unmatched left record.
    pub fn left_join<R: Entity>(
        self,
        relation: impl Into<JoinKeys<L, R>>,
    ) -> Result<Join<L, R, Left>, BuildError> {
        Join::new(self, relation.into())
    }
}

fn position(columns: &[&str], key: &str) -> Result<usize, BuildError> {
    columns
        .iter()
        .position(|name| *name == key)
        .ok_or(BuildError::UnknownColumn)
}

impl<L: Model, R: Entity, Kind> Join<L, R, Kind> {
    fn new(source: Select<L>, keys: JoinKeys<L, R>) -> Result<Self, BuildError> {
        let target = R::table()?;
        if source.table.columns.len() + target.columns.len() > MAX_COLUMNS {
            return Err(BuildError::ColumnCount);
        }
        let left_key = position(source.table.columns, keys.left.name)?;
        let right_key = position(target.columns, keys.right.name)?;
        Ok(Self {
            source,
            target,
            left_key,
            right_key,
            conditions: vec![],
            orderings: vec![],
            kind: PhantomData,
        })
    }

    /// Restrict matches on the right. In a left join, unmatched left records survive.
    pub fn on(&mut self, condition: Predicate<R>) -> Result<&mut Self, BuildError> {
        condition.check_columns(self.target.columns)?;
        let terms: usize = self.conditions.iter().map(|p| p.terms).sum();
        let bindings: usize = self.conditions.iter().map(|p| p.bindings.len()).sum();
        self.source
            .check_filter_room(terms + condition.terms, bindings + condition.bindings.len())?;
        self.conditions.push(condition);
        Ok(self)
    }

    /// Append a right-hand ordering after any orderings of the source.
    pub fn order_by<T>(
        &mut self,
        column: &Column<R, T>,
        direction: Order,
    ) -> Result<&mut Self, BuildError> {
        position(self.target.columns, column.name)?;
        if self.orderings.len() + self.source.orderings.len() >= MAX_ORDERINGS {
            return Err(BuildError::TooManyOrderings);
        }
        self.orderings.push((column.name, direction));
        Ok(self)
    }

    fn statement(&self, outer: bool, dialect: Dialect) -> (String, Vec<Vec<u8>>) {
        let mut sql = b"SELECT ".to_vec();
        let left = &self.source.table;
        let right = &self.target;
        fields(&mut sql, b"l.", left.columns);
        sql.extend_from_slice(b", ");
        fields(&mut sql, b"r.", right.columns);
        sql.extend_from_slice(b" FROM ");
        table(&mut sql, left);
        sql.extend_from_slice(if outer {
            b" AS l LEFT JOIN "
        } else {
            b" AS l INNER JOIN "
        });
        table(&mut sql, right);
        sql.extend_from_slice(b" AS r ON l.");
        quoted(&mut sql, left.columns[self.left_key]);
        sql.extend_from_slice(b" = r.");
        quoted(&mut sql, right.columns[self.right_key]);

        let sqlite = dialect == Dialect::Sqlite;
        let mut number = 1;
        let mut values = Vec::new();
        for condition in &self.conditions {
            sql.extend_from_slice(b" AND ");
            condition.render_qualified(&mut sql, sqlite, &mut number, b"r.");
            values.extend(condition.bindings.iter().cloned());
        }
        for (index, filter) in self.source.filters.iter().enumerate() {
            sql.extend_from_slice(if index == 0 { b" WHERE " } else { b" AND " });
            filter.render_qualified(&mut sql, sqlite, &mut number, b"l.");
            values.extend(filter.bindings.iter().cloned());
        }

        let mut first = true;
        for (prefix, orderings) in [(b"l.", &self.source.orderings), (b"r.", &self.orderings)] {
            for &(name, direction) in orderings {
                sql.extend_from_slice(if first { b" ORDER BY " } else { b", " });
                first = false;
                sql.extend_from_slice(prefix);
                quoted(&mut sql, name);
                sql.extend_from_slice(match direction {
                    Order::Asc => b" ASC",
                    Order::Desc => b" DESC",
                });
            }
        }
        sql.extend_from_slice(b" LIMIT ");
        verified::append_placeholder(&mut sql, sqlite, number);
        values.push(Param::Limit(self.source.limit).to_bytes());
        (
            String::from_utf8(sql).expect("JOIN syntax is ASCII"),
            values,
        )
    }

    fn decode(&self, raw: &[Option<Vec<u8>>]) -> Result<(L, Option<R>), RowError> {
        let width = self.source.table.columns.len();
        let row = Row::new(raw, width + self.target.columns.len())?;
        let (left, right) = raw.split_at(width);
        let record = L::from_row(left)?;
        if right.iter().all(Option::is_none) {
            return Ok((record, None));
        }
        let target = width + self.right_key;
        if row.id(self.left_key)? != row.id(target)? {
            return Err(RowError::Invalid {
                column: target,
                code: FieldCode::InvalidValue,
            });
        }
        let matched = R::from_row(right).map_err(|error| offset(error, width))?;
        Ok((record, Some(matched)))
    }
}

fn fields(sql: &mut Vec<u8>, prefix: &[u8], columns: &[&str]) {
    for (index, name) in columns.iter().enumerate() {
        if index > 0 {
            sql.extend_from_slice(b", ");
        }
        sql.extend_from_slice(prefix);
        quoted(sql, name);
    }
}

fn table<M: Model>(sql: &mut Vec<u8>, table: &Table<M>) {
    quoted(sql, table.schema);
    sql.push(b'.');
    quoted(sql, table.name);
}

// Match ordinary decoder errors to absolute result column positions.
fn offset(error: RowError, start: usize) -> RowError {
    let absolute = |column| start.saturating_add(column);
    match error {
        RowError::FieldCount { .. } => error,
        RowError::Null { column } => RowError::Null {
            column: absolute(column),
        },
        RowError::MissingColumn { column } => RowError::MissingColumn {
            column: absolute(column),
        },
        RowError::Invalid { column, code } => RowError::Invalid {
            column: absolute(column),
            code,
        },
    }
}

impl<L: Model, R: Entity, Kind> sealed::Sealed for Join<L, R, Kind> {}
impl<L: Model, R: Entity> ReadQuery for Join<L, R, Left> {
    type Output = (L, Option<R>);
    fn run<E, F>(self, dialect: Dialect, execute: F) -> Result<Vec<Self::Output>, FetchError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        let (sql, values) = self.statement(true, dialect);
        fetch_decoded(&sql, values, self.source.max_rows(), execute, |raw| {
            self.decode(raw)
        })
    }
}
impl<L: Model, R: Entity> ReadQuery for Join<L, R, Inner> {
    type Output = (L, R);
    fn run<E, F>(self, dialect: Dialect, execute: F) -> Result<Vec<Self::Output>, FetchError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        let (sql, values) = self.statement(false, dialect);
        fetch_decoded(&sql, values, self.source.max_rows(), execute, |raw| {
            let (left, right) = self.decode(raw)?;
            let column = self.source.table.columns.len() + self.right_key;
            Ok((left, right.ok_or(RowError::Null { column })?))
        })
    }
}
