//! Typed single-row and set-based changes. Values are always bound separately.
use super::database::Session;
use super::{
    verified, BindValue, BuildError, Column, ConstraintKind, FieldCode, FieldError, FieldWrite, Id,
    Model, RawRows, RowError, Table,
};

mod bulk;
mod conflict;
mod lookup;
mod returning;
pub(super) use bulk::run_batch;
pub use bulk::{BulkResult, BulkSession, BulkStatement};
pub use conflict::Conflict;
pub(super) use lookup::Lookup;
pub use lookup::{Creation, CreationResult};
pub(super) use returning::run_returning;
pub use returning::{ReturningResult, ReturningSession};

type Name = &'static str;
type Binding = Option<Vec<u8>>;
const MAX_BINDINGS: usize = 16;

fn check_binding(value: &Binding) -> Result<(), BuildError> {
    if let Some(bytes) = value {
        if bytes.len() > 8192 || bytes.contains(&0) {
            return Err(BuildError::InvalidBinding);
        }
    }
    Ok(())
}

fn check_write<M: Model>(column: Name, inserting: bool) -> Result<(), BuildError> {
    match M::field_write(column) {
        FieldWrite::Writable => Ok(()),
        FieldWrite::InsertOnly if inserting => Ok(()),
        _ => Err(BuildError::ReadOnly { column }),
    }
}

// All update and delete renderers, including bulk writes, share this rule.
// A plain equality filter cannot substitute for a compare-and-increment lock.
fn require_version<M: Model>(selected: Option<Name>) -> Result<(), BuildError> {
    if let Some(column) = M::lock_column()? {
        if selected != Some(column.name) {
            return Err(BuildError::VersionRequired {
                column: column.name,
            });
        }
    }
    Ok(())
}

// Compare only fields assigned by this statement. PostgreSQL compares NULLs
// safely and keeps the timestamp of an unchanged row even during an upsert.
fn update_clock(column: Name, prefix: &str, differences: Vec<String>) -> String {
    let changed = differences.join(" OR ");
    format!(
        r#""{column}" = CASE WHEN {changed} THEN statement_timestamp() ELSE {prefix}"{column}" END"#
    )
}

/// Distinguish the two typed builders when checking shared assignment methods.
pub trait WriteAction {
    fn check_field<M: Model>(&self, column: &'static str) -> Result<(), BuildError>;
}

impl WriteAction for New {
    fn check_field<M: Model>(&self, column: Name) -> Result<(), BuildError> {
        if self.defaults {
            return Err(BuildError::MixedDefaults);
        }
        check_write::<M>(column, true)
    }
}

impl WriteAction for Existing {
    fn check_field<M: Model>(&self, column: Name) -> Result<(), BuildError> {
        if self.resets.contains(&column) {
            return Err(BuildError::DuplicateColumn);
        }
        check_write::<M>(column, false)
    }
}

/// Insert-specific options.
pub struct New {
    defaults: bool,
    conflict: Option<conflict::ConflictSpec>,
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
    guards: Vec<Name>,
    // DEFAULT is an expression, never a bound value or an explicit NULL.
    resets: Vec<Name>,
}

#[derive(PartialEq, Eq)]
struct Rule {
    schema: Name,
    table: Name,
    name: Name,
    kind: ConstraintKind,
    field: Name,
}

/// A change set for exactly one model, consumed when submitted.
#[must_use]
pub struct Write<M: Model, Action> {
    table: Table<M>,
    fields: Vec<(Name, Binding)>,
    transport_fields: Vec<(Name, super::TransportValue)>,
    binary_expression: bool,
    transport_conditions: Vec<(Name, super::TransportValue)>,
    action: Action,
    protected_keys: Vec<Name>,
    rules: Vec<Rule>,
}

/// Insert one row. Omitted fields use database defaults.
pub type Insert<M> = Write<M, New>;
/// Update a single scoped row. No unfiltered constructor is exposed.
pub type Update<M> = Write<M, Existing>;

/// A single scoped deletion. Only predicates can be added to the scope.
#[must_use]
pub struct Delete<M: Model> {
    scope: Update<M>,
}

impl<M: Model> Delete<M> {
    /// Require at least one equality. Use a unique key whenever possible.
    pub fn new<T: BindValue>(
        table: Table<M>,
        key: Column<M, T>,
        value: &T,
    ) -> Result<Self, BuildError> {
        Ok(Self {
            scope: Update::new(table, key, value)?,
        })
    }

    /// Additional equalities, including ownership filters, are joined with AND.
    pub fn filter<T: BindValue>(
        mut self,
        column: Column<M, T>,
        value: &T,
    ) -> Result<Self, BuildError> {
        self.scope = self.scope.filter(column, value)?;
        Ok(self)
    }

    /// Require an expected state for deletion. A checked miss tests visibility
    /// without this condition. Use filter for ownership and visibility.
    pub fn guard<T: BindValue>(
        mut self,
        column: Column<M, T>,
        value: &T,
    ) -> Result<Self, BuildError> {
        self.scope = self.scope.guard(column, value)?;
        Ok(self)
    }

    /// Compare the declared lock column without incrementing it.
    pub fn expect_version(mut self, expected: Id) -> Result<Self, BuildError> {
        self.scope = self.scope.expect_version(expected)?;
        Ok(self)
    }

    /// Compare the expected version atomically. The returned row retains its version.
    pub fn optimistic_lock(
        mut self,
        column: Column<M, Id>,
        expected: Id,
    ) -> Result<Self, BuildError> {
        require_version::<M>(Some(column.name))?;
        self.scope = self.scope.compare_version(column, expected)?;
        Ok(self)
    }

    /// Return the deleted model in declaration order.
    pub fn statement(self) -> Result<WriteStatement, BuildError> {
        let columns = self.scope.table.columns;
        let plan = descriptor::existing(&self.scope, WriteKind::Delete);
        let mut statement = self.bulk_statement()?.returning(columns);
        statement.descriptor = plan;
        Ok(statement)
    }

    /// Preview a scoped deletion of all matches without RETURNING.
    pub fn bulk_statement(mut self) -> Result<BulkStatement, BuildError> {
        require_version::<M>(self.scope.action.lock)?;
        let sql = format!("DELETE FROM {}", self.scope.target());
        let conditions = std::mem::take(&mut self.scope.action.conditions);
        self.scope.finish(sql, conditions)
    }
}

/// Compare assignments with a loaded record. No I/O occurs until the caller
/// submits the resulting [Update]. Choose a unique key for the initial scope.
#[must_use]
pub struct Edit<'a, M: Model> {
    original: &'a M,
    key: Name,
    update: Update<M>,
}

impl<'a, M: Model> Edit<'a, M> {
    pub fn new<T: BindValue>(
        original: &'a M,
        table: Table<M>,
        key: Column<M, T>,
    ) -> Result<Self, BuildError> {
        let value = key.original(original)?.ok_or(BuildError::NullKey)?;
        let mut update = Update::new(table, key, value)?;
        if let Some(version) = M::lock_column()? {
            let expected = *version.original(original)?.ok_or(BuildError::NullKey)?;
            update = update.compare_version(version, expected)?;
        }
        Ok(Self {
            original,
            key: key.name,
            update,
        })
    }

    /// Compare and increment the original version only for a nonempty edit.
    pub fn optimistic_lock(mut self, version: Column<M, Id>) -> Result<Self, BuildError> {
        check_write::<M>(version.name, false)?;
        if self.changed(&version) {
            return Err(BuildError::ProtectedColumn);
        }
        let expected = *version
            .original(self.original)?
            .ok_or(BuildError::NullKey)?;
        self.update = self.update.optimistic_lock(version, expected)?;
        Ok(self)
    }

    /// A second assignment replaces the first. Restoring the original value
    /// removes this field from the eventual SET list.
    pub fn set<T: BindValue + PartialEq>(
        mut self,
        column: Column<M, T>,
        value: &T,
    ) -> Result<Self, BuildError> {
        self.reset(column.name)?;
        if column.original(self.original)? != Some(value) {
            self.update = self.update.set(column, value)?;
        }
        Ok(self)
    }

    /// Clear a nullable field. An originally absent value becomes unchanged.
    pub fn set_null<T>(mut self, column: Column<M, T>) -> Result<Self, BuildError> {
        self.reset(column.name)?;
        if !column.nullable {
            return Err(BuildError::NotNullable);
        }
        if column.original(self.original)?.is_some() {
            self.update = self.update.set_null(column)?;
        }
        Ok(self)
    }

    /// Request the database default. The stored value is unknown until the write.
    pub fn set_default<T>(mut self, column: Column<M, T>) -> Result<Self, BuildError> {
        self.reset(column.name)?;
        self.update = self.update.set_default(column)?;
        Ok(self)
    }

    fn reset(&mut self, name: Name) -> Result<(), BuildError> {
        self.update.check(name)?;
        check_write::<M>(name, false)?;
        if name == self.key || Some(name) == self.update.action.lock {
            return Err(BuildError::ProtectedColumn);
        }
        self.update.fields.retain(|(field, _)| *field != name);
        self.update
            .transport_fields
            .retain(|(field, _)| *field != name);
        self.update.action.resets.retain(|field| *field != name);
        Ok(())
    }

    pub fn changed<T>(&self, column: &Column<M, T>) -> bool {
        self.update.action.resets.contains(&column.name)
            || self
                .update
                .fields
                .iter()
                .any(|(name, _)| *name == column.name)
    }

    pub fn has_changes(&self) -> bool {
        !self.update.is_empty()
    }

    /// The returned update keeps the edit's key protected against reassignment.
    /// None means no write is required. It says nothing about current DB state.
    pub fn into_update(self) -> Option<Update<M>> {
        if self.has_changes() {
            Some(self.update.protect_keys(self.key, None))
        } else {
            None
        }
    }
}

mod descriptor;
pub use descriptor::{WriteDescriptor, WriteKind};

/// A validated statement passed to a driver. No public raw SQL constructor.
pub struct WriteStatement {
    descriptor: Option<WriteDescriptor>,
    transport_inputs: Vec<super::TransportValue>,
    binary_expression: bool,
    result_formats: Vec<super::TransportKind>,
    sql: String,
    bindings: Vec<Binding>,
    rules: Vec<Rule>,
}

impl WriteStatement {
    pub fn transport_inputs(&self) -> &[super::TransportValue] {
        &self.transport_inputs
    }
    pub fn result_formats(&self) -> &[super::TransportKind] {
        &self.result_formats
    }
    pub fn supports_transport(&self, dialect: super::Dialect, binary: bool) -> bool {
        self.supports_dialect(dialect)
            || (dialect == super::Dialect::Sqlite && binary && !self.binary_expression)
    }
    pub fn supports_dialect(&self, dialect: super::Dialect) -> bool {
        dialect == super::Dialect::Postgres
            || (!self.binary_expression
                && !self
                    .transport_inputs
                    .iter()
                    .any(|v| v.kind() == super::TransportKind::Binary)
                && !self.result_formats.contains(&super::TransportKind::Binary))
    }

    /// Plain validated structure, when all options fit that subset. No SQL dialect is implied.
    pub fn descriptor(&self) -> Option<&WriteDescriptor> {
        self.descriptor.as_ref()
    }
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
    Field(FieldError),
    Decode(RowError),
    /// Index in the returned records across all chunks, starting at zero.
    DecodeAt {
        row: usize,
        error: RowError,
    },
    TooManyRows,
    CountOverflow,
    Lookup(super::FetchError<E>),
    /// The insert was skipped and a fresh scoped read found no winner.
    ConflictNotFound,
}

impl<E> From<BuildError> for WriteError<E> {
    fn from(error: BuildError) -> Self {
        Self::Build(error)
    }
}

/// Result of a checked update or deletion. A guarded miss is classified by a
/// separate existence check and describes visibility at the time of that read.
#[must_use]
#[derive(Debug, PartialEq, Eq)]
pub enum WriteOutcome<M> {
    /// The statement returned the updated or deleted row.
    Applied(M),
    /// No record was visible within the key and all ordinary filters.
    Missing,
    /// No row was written, but the scope still contains a visible record.
    Conflict,
}

/// A checked write in its own transaction.
pub type CheckedWriteResult<M, E> =
    Result<WriteOutcome<M>, super::database::TransactionError<WriteError<E>, E>>;

/// Result of a single automatically wrapped transaction.
pub type WriteResult<M, E> = Result<Option<M>, super::database::TransactionError<WriteError<E>, E>>;

impl<M: Model, Action: WriteAction> Write<M, Action> {
    // Association builders bind the owner and, for a join, the target before
    // exposing the builder. Neither key may be reassigned or left out of a lookup.
    pub(super) fn protect_keys(mut self, owner: Name, target: Option<Name>) -> Self {
        self.protected_keys.push(owner);
        self.protected_keys.extend(target);
        self
    }

    // The local child key is separate from the owner's composite key.
    pub(super) fn protect_child(mut self, key: Name) -> Self {
        self.protected_keys.push(key);
        self
    }

    pub(super) fn protect_identity(mut self, names: &[Name]) -> Self {
        self.protected_keys.extend_from_slice(names);
        self
    }

    fn check(&self, name: Name) -> Result<(), BuildError> {
        if !self.table.columns.contains(&name) {
            return Err(BuildError::UnknownColumn);
        }
        Ok(())
    }

    /// Report a specific immediate database rejection against a model field.
    /// This never changes SQL or issues a separate validation query.
    pub fn constraint<T>(
        mut self,
        kind: ConstraintKind,
        column: Column<M, T>,
        name: &'static str,
    ) -> Result<Self, BuildError> {
        self.check(column.name)?;
        if !verified::valid_identifier(name.as_bytes()) {
            return Err(BuildError::InvalidIdentifier);
        }
        if self.rules.iter().any(|r| r.name == name) {
            return Err(BuildError::DuplicateConstraint);
        }
        if self.rules.len() >= 64 {
            return Err(BuildError::TooManyConstraints);
        }
        self.rules.push(Rule {
            schema: self.table.schema,
            table: self.table.name,
            kind,
            name,
            field: column.field,
        });
        Ok(self)
    }

    fn check_target(&self, name: Name) -> Result<(), BuildError> {
        self.check(name)?;
        self.action.check_field::<M>(name)?;
        if self.protected_keys.contains(&name) {
            return Err(BuildError::ProtectedColumn);
        }
        if self.fields.iter().any(|(field, _)| *field == name) {
            return Err(BuildError::DuplicateColumn);
        }
        Ok(())
    }

    fn check_assignment(&self, name: Name) -> Result<(), BuildError> {
        self.check_target(name)?;
        if self.fields.len() >= MAX_BINDINGS {
            return Err(BuildError::TooManyBindings);
        }
        Ok(())
    }

    /// Assign a declared value, validating any text length and domain constraints.
    pub fn set<T: BindValue>(
        mut self,
        column: Column<M, T>,
        value: &T,
    ) -> Result<Self, BuildError> {
        self.check_assignment(column.name)?;
        if let Some(check) = column.validate {
            check(value).map_err(|code| BuildError::InvalidValue {
                column: column.name,
                code,
            })?;
        }
        let transport = value.to_transport_value();
        let legacy = transport
            .clone()
            .into_text(super::TextEncoding::PostgresBinaryHex)
            .map_err(|_| BuildError::InvalidBinding)?;
        self.fields.push((column.name, legacy));
        self.transport_fields.push((column.name, transport));
        Ok(self)
    }

    /// Explicit NULL is distinct from omitting an assignment.
    pub fn set_null<T>(mut self, column: Column<M, T>) -> Result<Self, BuildError> {
        self.check_assignment(column.name)?;
        if !column.nullable {
            return Err(BuildError::NotNullable);
        }
        self.fields.push((column.name, None));
        let value = match column.transport_kind {
            super::TransportKind::Text => super::TransportValue::Text(None),
            super::TransportKind::Binary => super::TransportValue::Binary(None),
        };
        self.transport_fields.push((column.name, value));
        Ok(self)
    }

    fn target(&self) -> String {
        format!("\"{}\".\"{}\"", self.table.schema, self.table.name)
    }

    fn finish(
        self,
        mut sql: String,
        conditions: Vec<(Name, Vec<u8>)>,
    ) -> Result<BulkStatement, BuildError> {
        if self.fields.len() + conditions.len() > MAX_BINDINGS {
            return Err(BuildError::TooManyBindings);
        }
        let transport_inputs = self
            .transport_fields
            .into_iter()
            .chain(self.transport_conditions)
            .map(|(_, value)| value)
            .collect();
        let result_formats = self
            .table
            .columns
            .iter()
            .map(|name| M::field_transport_kind(name))
            .collect();
        let mut bindings: Vec<Binding> = self.fields.into_iter().map(|(_, value)| value).collect();
        for (index, (name, value)) in conditions.into_iter().enumerate() {
            sql.push_str(if index == 0 { " WHERE " } else { " AND " });
            bindings.push(Some(value));
            sql.push_str(&format!("\"{name}\" = ${}", bindings.len()));
        }
        bindings.iter().try_for_each(check_binding)?;
        Ok(BulkStatement(WriteStatement {
            descriptor: None,
            binary_expression: self.binary_expression,
            transport_inputs,
            result_formats,
            sql,
            bindings,
            rules: self.rules,
        }))
    }
}

impl<M: Model> Insert<M> {
    pub fn new(table: Table<M>) -> Self {
        Self {
            table,
            fields: Vec::new(),
            transport_fields: Vec::new(),
            binary_expression: false,
            transport_conditions: Vec::new(),
            rules: Vec::new(),
            protected_keys: Vec::new(),
            action: New {
                defaults: false,
                conflict: None,
                source: None,
            },
        }
    }

    /// Explicitly use database defaults for every column. An empty builder
    /// without this opt-in remains an error. Each such row uses one statement.
    pub fn default_values(mut self) -> Result<Self, BuildError> {
        if !self.fields.is_empty() {
            return Err(BuildError::MixedDefaults);
        }
        self.action.defaults = true;
        Ok(self)
    }

    fn default_statement(self) -> Result<BulkStatement, BuildError> {
        let sql = format!(
            "INSERT INTO {}{} DEFAULT VALUES{}",
            self.target(),
            self.insert_alias(),
            self.conflict_clause()?
        );
        self.finish(sql, Vec::new())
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

    fn insert_prefix(&self) -> String {
        let names: Vec<_> = self
            .fields
            .iter()
            .map(|(name, _)| format!("\"{name}\""))
            .collect();
        format!(
            "INSERT INTO {}{} ({})",
            self.target(),
            self.insert_alias(),
            names.join(", ")
        )
    }

    /// Render PostgreSQL SQL with numbered parameters.
    pub fn statement(self) -> Result<WriteStatement, BuildError> {
        let descriptor = descriptor::insert(&self);
        if self.action.defaults {
            let columns = self.table.columns;
            return Ok(self.default_statement()?.returning(columns));
        }
        if self.fields.is_empty() {
            return Err(BuildError::EmptyWrite);
        }
        let mut sql = self.insert_prefix();
        let mut params: Vec<_> = (1..=self.fields.len()).map(|i| format!("${i}")).collect();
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
        sql.push_str(&self.conflict_clause()?);
        let columns = self.table.columns;
        let mut statement = self.finish(sql, Vec::new())?.returning(columns);
        statement.descriptor = descriptor;
        Ok(statement)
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
            transport_fields: Vec::new(),
            binary_expression: false,
            transport_conditions: Vec::new(),
            rules: Vec::new(),
            protected_keys: Vec::new(),
            action: Existing {
                conditions: Vec::new(),
                lock: None,
                guards: Vec::new(),
                resets: Vec::new(),
            },
        }
        .filter(key, value)
    }

    fn is_empty(&self) -> bool {
        self.fields.is_empty() && self.action.resets.is_empty()
    }

    /// Reset a writable field to its current database default. PostgreSQL
    /// uses NULL if no default is defined. A reset touches the update clock.
    pub fn set_default<T>(mut self, column: Column<M, T>) -> Result<Self, BuildError> {
        self.check_target(column.name)?;
        self.action.resets.push(column.name);
        Ok(self)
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
        let transport = value.to_transport_value();
        let legacy = transport
            .clone()
            .into_text(super::TextEncoding::PostgresBinaryHex)
            .map_err(|_| BuildError::InvalidBinding)?
            .ok_or(BuildError::InvalidBinding)?;
        self.action.conditions.push((column.name, legacy));
        self.transport_conditions.push((column.name, transport));
        Ok(self)
    }

    /// Require an expected state for the update. A checked miss tests visibility
    /// without this condition. Use filter for ownership and visibility.
    pub fn guard<T: BindValue>(self, column: Column<M, T>, value: &T) -> Result<Self, BuildError> {
        let name = column.name;
        let mut change = self.filter(column, value)?;
        change.action.guards.push(name);
        Ok(change)
    }

    /// Compare a positive version and increment it in the same statement.
    pub fn optimistic_lock(self, column: Column<M, Id>, expected: Id) -> Result<Self, BuildError> {
        if M::lock_column()?.is_some() {
            require_version::<M>(Some(column.name))?;
        } else {
            check_write::<M>(column.name, false)?;
        }
        self.compare_version(column, expected)
    }

    /// Check the model's declared version and increment it on a successful update.
    pub fn expect_version(self, expected: Id) -> Result<Self, BuildError> {
        let column = M::lock_column()?.ok_or(BuildError::NoLockVersion)?;
        self.compare_version(column, expected)
    }

    // Deletes compare the version too, but never increment it.
    fn compare_version(self, column: Column<M, Id>, expected: Id) -> Result<Self, BuildError> {
        if self.action.lock.is_some() {
            return Err(BuildError::DuplicateColumn);
        }
        let name = column.name;
        let mut change = self.filter(column, &expected)?;
        change.action.lock = Some(name);
        Ok(change)
    }

    /// Render PostgreSQL SQL. The update cannot proceed without a predicate.
    pub fn statement(self) -> Result<WriteStatement, BuildError> {
        let columns = self.table.columns;
        let plan = descriptor::existing(&self, WriteKind::Update);
        let mut statement = self.bulk_statement()?.returning(columns);
        statement.descriptor = plan;
        Ok(statement)
    }

    /// Preview a scoped update of all matches without RETURNING.
    pub fn bulk_statement(mut self) -> Result<BulkStatement, BuildError> {
        if self.is_empty() {
            return Err(BuildError::EmptyWrite);
        }
        require_version::<M>(self.action.lock)?;
        // Clearing an eight-column link needs nine predicates. Keep every
        // predicate bound and use static SQL NULL for an oversized clear.
        let clear = self.fields.len() + self.action.conditions.len() > MAX_BINDINGS
            && self.fields.iter().all(|(_, value)| value.is_none());
        let mut assignments = Vec::new();
        for (index, (name, _)) in self.fields.iter().enumerate() {
            if Some(*name) == self.action.lock {
                return Err(BuildError::DuplicateColumn);
            }
            assignments.push(if clear {
                format!(r#""{name}" = NULL"#)
            } else {
                format!(r#""{name}" = ${}"#, index + 1)
            });
        }
        for name in &self.action.resets {
            if Some(*name) == self.action.lock {
                return Err(BuildError::DuplicateColumn);
            }
            assignments.push(format!(r#""{name}" = DEFAULT"#));
        }
        if let Some(name) = self.action.lock {
            assignments.push(format!("\"{name}\" = \"{name}\" + 1"));
        }
        if let Some(column) = self.table.updated_at {
            // A default can be volatile and cannot be compared as a value.
            if self.action.lock.is_some() || !self.action.resets.is_empty() {
                assignments.push(format!(r#""{column}" = statement_timestamp()"#));
            } else {
                let comparisons = self
                    .fields
                    .iter()
                    .enumerate()
                    .map(|(i, (name, _))| {
                        if clear {
                            format!(r#""{name}" IS NOT NULL"#)
                        } else {
                            format!(r#""{name}" IS DISTINCT FROM ${}"#, i + 1)
                        }
                    })
                    .collect();
                assignments.push(update_clock(column, "", comparisons));
            }
        }
        if clear {
            self.binary_expression |= self
                .transport_fields
                .iter()
                .any(|(_, value)| value.kind() == super::TransportKind::Binary);
            self.fields.clear();
            self.transport_fields.clear();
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

    /// Match only verified server metadata. Drivers without it keep adapter errors.
    fn matches_constraint(
        _error: &Self::Error,
        _kind: ConstraintKind,
        _schema: &str,
        _table: &str,
        _name: &str,
    ) -> bool {
        false
    }

    /// Delete a scoped record on the current transaction. No match returns None.
    fn delete<M: Model>(
        &mut self,
        delete: Delete<M>,
    ) -> Result<Option<M>, WriteError<Self::Error>> {
        run(self, delete.statement())
    }

    /// Like delete, classifying a miss using the same rules as [Self::update_checked].
    fn delete_checked<M: Model>(
        &mut self,
        delete: Delete<M>,
    ) -> Result<WriteOutcome<M>, WriteError<Self::Error>> {
        let scope = delete.scope.miss_scope()?;
        let row = self.delete(delete)?;
        lookup::outcome(self, row, scope)
    }

    /// Return the updated record or distinguish a conflict from a missing row.
    /// Only a miss with a guard or optimistic lock issues SELECT EXISTS. The
    /// read retains every ordinary filter and runs on this same transaction.
    /// Return an error from the callback if a miss must roll back earlier writes.
    fn update_checked<M: Model>(
        &mut self,
        update: Update<M>,
    ) -> Result<WriteOutcome<M>, WriteError<Self::Error>> {
        let scope = update.miss_scope()?;
        let row = self.update(update)?;
        lookup::outcome(self, row, scope)
    }

    /// Read by unique key first. If absent, try insertion and resolve a racing winner.
    fn find_or_create<M: Model>(
        &mut self,
        insert: Insert<M>,
        key: Conflict<M>,
    ) -> Result<Creation<M>, WriteError<Self::Error>> {
        Lookup::new(insert, key)?.resolve(self, true)
    }

    /// Try insertion first. Read by unique key only if the insert was skipped.
    fn create_or_find<M: Model>(
        &mut self,
        insert: Insert<M>,
        key: Conflict<M>,
    ) -> Result<Creation<M>, WriteError<Self::Error>> {
        Lookup::new(insert, key)?.resolve(self, false)
    }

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
    if !statement.supports_transport(tx.dialect(), tx.supports_binary_transport()) {
        return Err(WriteError::Build(BuildError::UnsupportedDialect));
    }
    let rows = tx
        .execute_write(&statement)
        .map_err(|error| classify::<S>(&statement.rules, error))?;
    match rows.len() {
        0 => Ok(None),
        1 => M::from_row(&rows[0]).map(Some).map_err(WriteError::Decode),
        _ => Err(WriteError::TooManyRows),
    }
}

fn classify<S: WriteSession>(rules: &[Rule], error: S::Error) -> WriteError<S::Error> {
    for rule in rules {
        if S::matches_constraint(&error, rule.kind, rule.schema, rule.table, rule.name) {
            return WriteError::Field(FieldError {
                field: rule.field,
                code: FieldCode::Constraint(rule.kind),
            });
        }
    }
    WriteError::Adapter(error)
}
