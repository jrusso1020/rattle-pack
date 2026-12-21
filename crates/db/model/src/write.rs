//! Typed, single-row data changes. Values are always bound separately.
use super::database::Session;
use super::{BindValue, BuildError, Column, Id, Model, RawRows, RowError, Table};

type Name = &'static str;
type Binding = Option<Vec<u8>>;
const MAX_BINDINGS: usize = 16;

/// Insert-specific options.
pub struct New {
    conflict: Option<Name>,
    source: Option<Source>,
}

struct Source {
    schema: Name,
    table: Name,
    key: Name,
    index: usize,
}

/// Update-specific conditions. The initial equality is mandatory.
pub struct Existing {
    conditions: Vec<(Name, Vec<u8>)>,
    lock: Option<Name>,
}

/// A change set for exactly one model, consumed when submitted.
#[must_use]
pub struct Write<M: Model, Action> {
    table: Table<M>,
    fields: Vec<(Name, Binding)>,
    action: Action,
}

/// Insert one row. Omitted fields use database defaults.
pub type Insert<M> = Write<M, New>;
/// Update a single scoped row. No unfiltered constructor is exposed.
pub type Update<M> = Write<M, Existing>;

/// A validated statement passed to a driver. No public raw SQL constructor.
pub struct WriteStatement {
    sql: String,
    bindings: Vec<Binding>,
}

impl WriteStatement {
    pub fn sql(&self) -> &str {
        &self.sql
    }

    pub fn bindings(&self) -> &[Binding] {
        &self.bindings
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum WriteError<E> {
    Build(BuildError),
    Adapter(E),
    Decode(RowError),
    TooManyRows,
}

impl<E> From<BuildError> for WriteError<E> {
    fn from(error: BuildError) -> Self {
        Self::Build(error)
    }
}

/// Result of a single automatically wrapped transaction.
pub type WriteResult<M, E> = Result<Option<M>, super::database::TransactionError<WriteError<E>, E>>;

impl<M: Model, Action> Write<M, Action> {
    fn check(&self, name: Name) -> Result<(), BuildError> {
        if !self.table.columns.contains(&name) {
            return Err(BuildError::UnknownColumn);
        }
        Ok(())
    }

    fn assign(mut self, name: Name, value: Binding) -> Result<Self, BuildError> {
        self.check(name)?;
        if self.fields.iter().any(|(field, _)| *field == name) {
            return Err(BuildError::DuplicateColumn);
        }
        if self.fields.len() >= MAX_BINDINGS {
            return Err(BuildError::TooManyBindings);
        }
        self.fields.push((name, value));
        Ok(self)
    }

    /// Assign a declared value, validating any text length and domain constraints.
    pub fn set<T: BindValue>(self, column: Column<M, T>, value: &T) -> Result<Self, BuildError> {
        if let Some(check) = column.validate {
            check(value).map_err(|code| BuildError::InvalidValue {
                column: column.name,
                code,
            })?;
        }
        self.assign(column.name, Some(value.to_bind_bytes()))
    }

    /// Explicit NULL is distinct from omitting an assignment.
    pub fn set_null<T>(self, column: Column<M, T>) -> Result<Self, BuildError> {
        if !column.nullable {
            return Err(BuildError::NotNullable);
        }
        self.assign(column.name, None)
    }

    fn target(&self) -> String {
        format!("\"{}\".\"{}\"", self.table.schema, self.table.name)
    }

    fn finish(
        self,
        mut sql: String,
        conditions: Vec<(Name, Vec<u8>)>,
    ) -> Result<WriteStatement, BuildError> {
        if self.fields.len() + conditions.len() > MAX_BINDINGS {
            return Err(BuildError::TooManyBindings);
        }
        let mut bindings: Vec<Binding> = self.fields.into_iter().map(|(_, value)| value).collect();
        for (index, (name, value)) in conditions.into_iter().enumerate() {
            sql.push_str(if index == 0 { " WHERE " } else { " AND " });
            bindings.push(Some(value));
            sql.push_str(&format!("\"{name}\" = ${}", bindings.len()));
        }
        sql.push_str(" RETURNING ");
        for (index, name) in self.table.columns.iter().enumerate() {
            if index > 0 {
                sql.push_str(", ");
            }
            sql.push_str(&format!("\"{name}\""));
        }
        Ok(WriteStatement { sql, bindings })
    }
}

impl<M: Model> Insert<M> {
    pub fn new(table: Table<M>) -> Self {
        Self {
            table,
            fields: Vec::new(),
            action: New {
                conflict: None,
                source: None,
            },
        }
    }

    /// Copy a matching key from another table using INSERT ... SELECT.
    /// A missing parent produces no row. Use a unique source column.
    pub fn set_from<P: Model, T: BindValue>(
        self,
        column: Column<M, T>,
        table: Table<P>,
        key: Column<P, T>,
        value: &T,
    ) -> Result<Self, BuildError> {
        if !table.columns.contains(&key.name) {
            return Err(BuildError::UnknownColumn);
        }
        if self.action.source.is_some() {
            return Err(BuildError::MultipleSources);
        }
        let source = Source {
            schema: table.schema,
            table: table.name,
            key: key.name,
            index: self.fields.len(),
        };
        let mut change = self.set(column, value)?;
        change.action.source = Some(source);
        Ok(change)
    }

    /// A duplicate on this unique key produces no row.
    pub fn on_conflict_do_nothing<T>(mut self, key: Column<M, T>) -> Result<Self, BuildError> {
        self.check(key.name)?;
        if self.action.conflict.is_some() {
            return Err(BuildError::DuplicateColumn);
        }
        self.action.conflict = Some(key.name);
        Ok(self)
    }

    /// Render PostgreSQL SQL with numbered parameters.
    pub fn statement(self) -> Result<WriteStatement, BuildError> {
        if self.fields.is_empty() {
            return Err(BuildError::EmptyWrite);
        }
        let mut names = Vec::new();
        let mut params = Vec::new();
        for (index, (name, _)) in self.fields.iter().enumerate() {
            names.push(format!("\"{name}\""));
            params.push(format!("${}", index + 1));
        }
        let mut sql = format!("INSERT INTO {} ({})", self.target(), names.join(", "));
        if let Some(source) = &self.action.source {
            let key = format!("\"{}\"", source.key);
            params[source.index] = key.clone();
            sql.push_str(&format!(
                " SELECT {} FROM \"{}\".\"{}\" WHERE {key} = ${}",
                params.join(", "),
                source.schema,
                source.table,
                source.index + 1,
            ));
        } else {
            sql.push_str(&format!(" VALUES ({})", params.join(", ")));
        }
        if let Some(key) = self.action.conflict {
            sql.push_str(&format!(" ON CONFLICT (\"{key}\") DO NOTHING"));
        }
        self.finish(sql, Vec::new())
    }
}

impl<M: Model> Update<M> {
    pub fn new<T: BindValue>(
        table: Table<M>,
        key: Column<M, T>,
        value: &T,
    ) -> Result<Self, BuildError> {
        Self {
            table,
            fields: Vec::new(),
            action: Existing {
                conditions: Vec::new(),
                lock: None,
            },
        }
        .filter(key, value)
    }

    /// Add a required equality, for example a parent key or expected state.
    pub fn filter<T: BindValue>(
        mut self,
        column: Column<M, T>,
        value: &T,
    ) -> Result<Self, BuildError> {
        self.check(column.name)?;
        if self
            .action
            .conditions
            .iter()
            .any(|(name, _)| *name == column.name)
        {
            return Err(BuildError::DuplicateColumn);
        }
        if self.action.conditions.len() >= MAX_BINDINGS {
            return Err(BuildError::TooManyBindings);
        }
        self.action
            .conditions
            .push((column.name, value.to_bind_bytes()));
        Ok(self)
    }

    /// Compare a positive version and increment it in the same statement.
    pub fn optimistic_lock(self, column: Column<M, Id>, expected: Id) -> Result<Self, BuildError> {
        if self.action.lock.is_some() {
            return Err(BuildError::DuplicateColumn);
        }
        let name = column.name;
        let mut change = self.filter(column, &expected)?;
        change.action.lock = Some(name);
        Ok(change)
    }

    /// Render PostgreSQL SQL. The update cannot proceed without a predicate.
    pub fn statement(mut self) -> Result<WriteStatement, BuildError> {
        if self.fields.is_empty() {
            return Err(BuildError::EmptyWrite);
        }
        let mut assignments = Vec::new();
        for (index, (name, _)) in self.fields.iter().enumerate() {
            if Some(*name) == self.action.lock {
                return Err(BuildError::DuplicateColumn);
            }
            assignments.push(format!("\"{name}\" = ${}", index + 1));
        }
        if let Some(name) = self.action.lock {
            assignments.push(format!("\"{name}\" = \"{name}\" + 1"));
        }
        let sql = format!("UPDATE {} SET {}", self.target(), assignments.join(", "));
        let conditions = std::mem::take(&mut self.action.conditions);
        self.finish(sql, conditions)
    }
}

/// Opt-in transaction capability. A driver must abort on excess rows.
/// Propagate any write or decoding failure from the transaction callback.
pub trait WriteSession: Session {
    fn execute_write(&mut self, statement: &WriteStatement) -> Result<RawRows, Self::Error>;

    fn insert<M: Model>(
        &mut self,
        insert: Insert<M>,
    ) -> Result<Option<M>, WriteError<Self::Error>> {
        run(self, insert.statement())
    }

    fn update<M: Model>(
        &mut self,
        update: Update<M>,
    ) -> Result<Option<M>, WriteError<Self::Error>> {
        run(self, update.statement())
    }
}

fn run<M: Model, S: WriteSession>(
    tx: &mut S,
    statement: Result<WriteStatement, BuildError>,
) -> Result<Option<M>, WriteError<S::Error>> {
    let statement = statement.map_err(WriteError::Build)?;
    let rows = tx.execute_write(&statement).map_err(WriteError::Adapter)?;
    match rows.len() {
        0 => Ok(None),
        1 => M::from_row(&rows[0]).map(Some).map_err(WriteError::Decode),
        _ => Err(WriteError::TooManyRows),
    }
}
