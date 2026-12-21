//! Resolve a unique insert without replacing a concurrent winner.
use super::super::{database::TransactionError, PageLimit, Select};
use super::super::{
    schema::{IndexKey, IndexPredicate},
    Text,
};
use super::{
    run, BindValue, BuildError, Column, Conflict, Insert, Model, Table, WriteError, WriteSession,
    WriteStatement,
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

// Reuse the bytes encoded by Insert::set. No caller-supplied SQL or
// independently constructed search conditions can widen a lookup.
struct Key<'a>(&'a [u8]);
impl BindValue for Key<'_> {
    fn to_bind_bytes(&self) -> Vec<u8> {
        self.0.to_vec()
    }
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
                    query.eq(&Column::new(column)?, &Key(bytes))?;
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
            let field = Column::<M, ()>::new(column)?;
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
