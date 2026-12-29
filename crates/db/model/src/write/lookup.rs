//! Scoped reads derived from typed writes.
use super::super::{database::TransactionError, PageLimit, Select};
use super::super::{
    schema::{IndexKey, IndexPredicate},
    Text,
};
use super::{
    run, BindValue, BuildError, Column, Conflict, Insert, Model, Table, Update, WriteError,
    WriteOutcome, WriteSession, WriteStatement,
};

/// A stored record and whether this call inserted it.
#[derive(Debug, PartialEq, Eq)]
pub enum Creation<M> {
    Created(M),
    Found(M),
}

impl<M> Creation<M> {
    pub fn into_record(self) -> M {
        match self {
            Self::Created(row) | Self::Found(row) => row,
        }
    }
}

pub type CreationResult<M, E> = Result<Creation<M>, TransactionError<WriteError<E>, E>>;

pub(crate) struct Lookup<M: Model> {
    query: Select<M>,
    statement: WriteStatement,
}

// Reuse the bytes encoded by the write builder. No caller-supplied SQL or
// independently constructed search conditions can widen a lookup.
struct Key<'a>(&'a [u8], super::super::TransportValue);
impl BindValue for Key<'_> {
    fn to_transport_value(&self) -> super::super::TransportValue {
        self.1.clone()
    }
    fn to_bind_bytes(&self) -> Vec<u8> {
        self.0.to_vec()
    }
}

impl<M: Model> Update<M> {
    // The initial equality is mandatory. Only explicitly marked conditions
    // may be omitted, even when further ownership filters follow a guard.
    pub(super) fn miss_scope(&self) -> Result<Option<Select<M>>, BuildError> {
        let action = &self.action;
        if action.lock.is_none() && action.guards.is_empty() {
            return Ok(None);
        }
        let table = &self.table;
        let mut query = Select::new(
            Table::new(table.schema, table.name, table.columns)?,
            PageLimit::new(1).unwrap(),
        );
        for (index, (name, bytes)) in action.conditions.iter().enumerate() {
            if Some(*name) != action.lock && !action.guards.contains(name) {
                query.eq(
                    &Column::new(name)?,
                    &Key(
                        bytes,
                        self.transport_conditions
                            .get(index)
                            .ok_or(BuildError::InvalidBinding)?
                            .1
                            .clone(),
                    ),
                )?;
            }
        }
        Ok(Some(query))
    }
}

pub(super) fn outcome<M: Model, S: WriteSession>(
    tx: &mut S,
    row: Option<M>,
    scope: Option<Select<M>>,
) -> Result<WriteOutcome<M>, WriteError<S::Error>> {
    if let Some(row) = row {
        return Ok(WriteOutcome::Applied(row));
    }
    if let Some(mut query) = scope {
        // Classification must observe the guarded mutation's current view. Ordinary
        // public exists remains a nonlocking consistent read on MySQL.
        query.with_dialect(tx.dialect());
        if query
            .fetch_exists_for_write(|sql, params, max| tx.select(sql, params, max))
            .map_err(WriteError::Lookup)?
        {
            return Ok(WriteOutcome::Conflict);
        }
    }
    Ok(WriteOutcome::Missing)
}

impl<M: Model> Lookup<M> {
    pub(crate) fn new(insert: Insert<M>, key: Conflict<M>) -> Result<Self, BuildError> {
        if insert.action.source.is_some() {
            return Err(BuildError::LookupSource);
        }
        let insert = insert.on_conflict(key)?;
        let target = insert.action.conflict.as_ref().unwrap();
        if !target.replacements.is_empty() {
            return Err(BuildError::LookupReplacement);
        }
        let table = &insert.table;
        let mut query = Select::new(
            Table::new(table.schema, table.name, table.columns)?,
            PageLimit::new(2).unwrap(),
        );
        let assignment = |column| {
            insert
                .fields
                .iter()
                .find(|(name, _)| *name == column)
                .map(|(_, value)| value.as_deref())
                .ok_or(BuildError::MissingAssignment { column })
        };
        for &key in &target.keys {
            let column = key.column();
            let bytes = assignment(column)?.ok_or(BuildError::NullKey)?;
            match key {
                IndexKey::Column(_) => {
                    query.eq(
                        &Column::new(column)?,
                        &Key(
                            bytes,
                            insert
                                .transport_fields
                                .iter()
                                .find(|(name, _)| *name == column)
                                .ok_or(BuildError::InvalidBinding)?
                                .1
                                .clone(),
                        ),
                    )?;
                }
                IndexKey::Lower(_) => {
                    let text = super::conflict::key_text(column, bytes)?;
                    query.filter(Column::<M, Text>::new(column)?.eq_lower(&text))?;
                }
            }
        }
        if let Some(predicate) = target.predicate {
            let column = predicate.column();
            let is_null = assignment(column)?.is_none();
            if is_null != matches!(predicate, IndexPredicate::IsNull(_)) {
                return Err(BuildError::OutsidePredicate { column });
            }
            let field =
                Column::<M, ()>::mapped_kind(column, column, M::field_transport_kind(column))?;
            if is_null {
                query.is_null(&field)?;
            } else {
                query.is_not_null(&field)?;
            }
        }
        Ok(Self {
            query,
            statement: insert.statement()?,
        })
    }

    pub(crate) fn resolve<S: WriteSession>(
        mut self,
        tx: &mut S,
        lookup_first: bool,
    ) -> Result<Creation<M>, WriteError<S::Error>> {
        self.query.with_dialect(tx.dialect());
        let find = |tx: &mut S| {
            let mut rows = self
                .query
                .fetch(|sql, params, cap| tx.select(sql, params, cap))
                .map_err(WriteError::Lookup)?;
            if rows.len() > 1 {
                return Err(WriteError::TooManyRows);
            }
            Ok(rows.pop())
        };
        if lookup_first {
            if let Some(existing) = find(tx)? {
                return Ok(Creation::Found(existing));
            }
        }
        if let Some(created) = run(tx, Ok(self.statement))? {
            return Ok(Creation::Created(created));
        }
        // At READ COMMITTED the winner can be invisible to the INSERT's
        // snapshot. Use a separate statement and never replay a skipped write.
        find(tx)?
            .map(Creation::Found)
            .ok_or(WriteError::ConflictNotFound)
    }
}
