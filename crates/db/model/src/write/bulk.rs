//! Count-only writes share the typed single-record builders.
use super::super::database::TransactionError;
use super::{
    classify, Binding, BuildError, Delete, Insert, Model, Name, Update, WriteError, WriteSession,
    WriteStatement, MAX_BINDINGS,
};

/// One bounded, generated statement without RETURNING.
pub struct BulkStatement(
    pub(super) WriteStatement,
    pub(super) Option<BulkInsertDescriptor>,
);

/// Builder-validated plain multi-row INSERT shape, independent of SQL dialect.
pub struct BulkInsertDescriptor {
    pub schema: &'static str,
    pub table: &'static str,
    pub columns: Vec<&'static str>,
    pub rows: usize,
}

impl BulkStatement {
    pub fn insert_descriptor(&self) -> Option<&BulkInsertDescriptor> {
        self.1.as_ref()
    }

    pub fn transport_inputs(&self) -> &[super::super::TransportValue] {
        self.0.transport_inputs()
    }
    pub fn supports_dialect(&self, dialect: super::super::Dialect) -> bool {
        if dialect == super::super::Dialect::Postgres {
            return true;
        }
        if !matches!(
            dialect,
            super::super::Dialect::Sqlite | super::super::Dialect::Mysql
        ) {
            return false;
        }
        let Some(shape) = self.1.as_ref() else {
            return false;
        };
        if shape.schema != "public"
            || shape.columns.is_empty()
            || shape.columns.len() > 16
            || shape.rows == 0
            || shape.rows > 16
            || shape.rows.checked_mul(shape.columns.len()) != Some(self.0.bindings.len())
            || self.0.bindings.len() > MAX_BINDINGS
        {
            return false;
        }
        if dialect == super::super::Dialect::Mysql {
            let Some(key) = shape.columns.iter().position(|name| *name == "id") else {
                return false;
            };
            if !(0..shape.rows).all(|row| {
                self.0.bindings[row * shape.columns.len() + key]
                    .as_ref()
                    .is_some_and(|bytes| {
                        super::super::Id::parse(bytes)
                            .is_some_and(|value| value.get().to_string().as_bytes() == bytes)
                    })
            }) {
                return false;
            }
        }
        let quote = if dialect == super::super::Dialect::Mysql {
            "`"
        } else {
            "\""
        };
        let columns = shape
            .columns
            .iter()
            .map(|name| format!("{quote}{name}{quote}"))
            .collect::<Vec<_>>()
            .join(", ");
        let values = (0..shape.rows)
            .map(|row| {
                format!(
                    "({})",
                    (0..shape.columns.len())
                        .map(|column| if dialect == super::super::Dialect::Mysql {
                            String::from(
                                if self.0.bindings[row * shape.columns.len() + column].is_none() {
                                    "NULL"
                                } else {
                                    "?"
                                },
                            )
                        } else {
                            format!("?{}", row * shape.columns.len() + column + 1)
                        })
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "INSERT INTO {quote}{}{quote}.{quote}{}{quote} ({columns}) VALUES {values}",
            shape.schema, shape.table
        );
        self.0.supports_dialect(dialect)
            && shape.schema == "public"
            && shape.rows <= 16
            && shape.columns.len() <= 16
            && sql.len() <= 8192
            && !shape.columns.is_empty()
            && shape.rows > 0
            && shape.rows.checked_mul(shape.columns.len()) == Some(self.0.bindings.len())
            && self.0.bindings.len() <= MAX_BINDINGS
            && self.0.transport_inputs.len() == self.0.bindings.len()
            && self
                .0
                .transport_inputs
                .iter()
                .zip(&self.0.bindings)
                .all(|(typed, legacy)| {
                    matches!(typed,super::super::TransportValue::Text(value) if value==legacy)
                        && legacy.as_ref().is_none_or(|value| {
                            value.len() <= 8192 && std::str::from_utf8(value).is_ok()
                        })
                })
    }

    pub fn sql(&self) -> &str {
        self.0.sql()
    }

    pub fn bindings(&self) -> &[Binding] {
        self.0.bindings()
    }

    pub(super) fn returning(mut self, columns: &[Name]) -> WriteStatement {
        self.0.sql.push_str(" RETURNING ");
        for (index, name) in columns.iter().enumerate() {
            if index > 0 {
                self.0.sql.push_str(", ");
            }
            self.0.sql.push_str(&format!("\"{name}\""));
        }
        self.0
    }
}

impl<M: Model> Insert<M> {
    /// Preview the multi-row statements. All rows must assign the same columns.
    /// Setter order may differ. NULL occupies a slot and omission uses a default.
    pub fn batch(mut rows: Vec<Self>) -> Result<Vec<BulkStatement>, BuildError> {
        let Some((first, rest)) = rows.split_first_mut() else {
            return Ok(Vec::new());
        };
        let width = first.fields.len();
        if width == 0 && !first.action.defaults {
            return Err(BuildError::EmptyWrite);
        }
        for (index, row) in rest.iter_mut().enumerate() {
            if row.table.schema != first.table.schema
                || row.table.name != first.table.name
                || row.table.updated_at != first.table.updated_at
                || row.action.defaults != first.action.defaults
                || row.action.conflict != first.action.conflict
                || row.rules != first.rules
                || row.fields.len() != width
            {
                return Err(BuildError::InconsistentBatch { row: index + 1 });
            }
            for (slot, (name, _)) in first.fields.iter().enumerate() {
                let at = row
                    .fields
                    .iter()
                    .position(|(key, _)| key == name)
                    .ok_or(BuildError::InconsistentBatch { row: index + 1 })?;
                row.fields.swap(slot, at);
                row.transport_fields.swap(slot, at);
            }
            row.check_conflict_values()?;
        }

        if first.action.defaults {
            return rows
                .into_iter()
                .map(|row| row.default_statement())
                .collect();
        }

        let plain = first.action.conflict.is_none()
            && first.table.updated_at.is_none()
            && first.action.source.is_none()
            && rest.iter().all(|row| row.action.source.is_none());
        let schema = first.table.schema;
        let table = first.table.name;
        let columns = first
            .fields
            .iter()
            .map(|(name, _)| *name)
            .collect::<Vec<_>>();
        let prefix = format!("{} VALUES ", first.insert_prefix());
        let conflict = first.conflict_clause()?;
        rows[0].check_batch_keys(&rows)?;
        let per_statement = MAX_BINDINGS / width;
        let mut statements = Vec::new();
        let mut rows = rows.into_iter();
        while let Some(mut first) = rows.next() {
            let mut sql = prefix.clone();
            let mut bindings = Vec::new();
            let mut transport_inputs = Vec::new();
            let result_formats = first
                .table
                .columns
                .iter()
                .map(|name| M::field_transport_kind(name))
                .collect();
            let rules = std::mem::take(&mut first.rules);
            let mut row_count = 0;
            for row in std::iter::once(first).chain(rows.by_ref().take(per_statement - 1)) {
                row_count += 1;
                if row.action.source.is_some() {
                    return Err(BuildError::BatchSource);
                }
                if !bindings.is_empty() {
                    sql.push_str(", ");
                }
                transport_inputs.extend(
                    row.transport_fields
                        .iter()
                        .chain(row.transport_conditions.iter())
                        .map(|(_, value)| value.clone()),
                );
                sql.push('(');
                for (index, (_, value)) in row.fields.into_iter().enumerate() {
                    super::check_binding(&value)?;
                    if index > 0 {
                        sql.push_str(", ");
                    }
                    bindings.push(value);
                    sql.push_str(&format!("${}", bindings.len()));
                }
                sql.push(')');
            }
            sql.push_str(&conflict);
            statements.push(BulkStatement(
                WriteStatement {
                    descriptor: None,
                    binary_expression: false,
                    transport_inputs,
                    result_formats,
                    sql,
                    bindings,
                    rules,
                },
                plain.then(|| BulkInsertDescriptor {
                    schema,
                    table,
                    columns: columns.clone(),
                    rows: row_count,
                }),
            ));
        }
        Ok(statements)
    }
}

/// Count of rows affected across all statements of one automatic transaction.
pub type BulkResult<E> = Result<u64, TransactionError<WriteError<E>, E>>;

/// An adapter with count-only execution. Propagate errors from transaction callbacks.
pub trait BulkSession: WriteSession {
    /// Return the actual count, excluding skipped rows.
    fn execute_bulk(&mut self, statement: &BulkStatement) -> Result<u64, Self::Error>;

    /// Validate the entire batch before sending the first bounded multi-row INSERT.
    fn insert_all<M: Model>(
        &mut self,
        rows: Vec<Insert<M>>,
    ) -> Result<u64, WriteError<Self::Error>> {
        run_batch(self, Insert::batch(rows)?)
    }

    /// Apply one scoped change to every matching row.
    fn update_all<M: Model>(&mut self, change: Update<M>) -> Result<u64, WriteError<Self::Error>> {
        run(self, change.bulk_statement()?)
    }

    /// Remove every row in the supplied scope.
    fn delete_all<M: Model>(&mut self, change: Delete<M>) -> Result<u64, WriteError<Self::Error>> {
        run(self, change.bulk_statement()?)
    }
}

pub(crate) fn run_batch<S: BulkSession>(
    tx: &mut S,
    statements: Vec<BulkStatement>,
) -> Result<u64, WriteError<S::Error>> {
    if statements
        .iter()
        .any(|statement| !statement.supports_dialect(tx.dialect()))
    {
        return Err(WriteError::Build(BuildError::UnsupportedDialect));
    }
    let mut total = 0u64;
    for statement in statements {
        let affected = run(tx, statement)?;
        total = total
            .checked_add(affected)
            .ok_or(WriteError::CountOverflow)?;
    }
    Ok(total)
}

fn run<S: BulkSession>(tx: &mut S, statement: BulkStatement) -> Result<u64, WriteError<S::Error>> {
    if !statement.supports_dialect(tx.dialect()) {
        return Err(WriteError::Build(BuildError::UnsupportedDialect));
    }
    tx.execute_bulk(&statement)
        .map_err(|error| classify::<S>(&statement.0.rules, error))
}
