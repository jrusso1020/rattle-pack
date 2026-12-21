//! Bounded typed results across all statements in a write.
use super::super::{database::TransactionError, PageLimit};
use super::{
    classify, BuildError, Delete, Insert, Model, RawRows, Update, WriteError, WriteSession,
    WriteStatement,
};

/// Actual records returned by a committed write. Skipped conflicts have no entry.
pub type ReturningResult<M, E> = Result<Vec<M>, TransactionError<WriteError<E>, E>>;

impl<M: Model> Insert<M> {
    /// Preview all statements with the complete model projection.
    pub fn batch_returning(rows: Vec<Self>) -> Result<Vec<WriteStatement>, BuildError> {
        let Some(first) = rows.first() else {
            return Ok(Vec::new());
        };
        let columns = first.table.columns;
        if let Some(row) = rows.iter().position(|r| r.table.columns != columns) {
            return Err(BuildError::InconsistentBatch { row });
        }
        Ok(Self::batch(rows)?
            .into_iter()
            .map(|stmt| stmt.returning(columns))
            .collect())
    }
}

/// Optional capability for drivers supporting multi-row RETURNING.
/// Propagate errors from transaction callbacks to roll back all changes.
pub trait ReturningSession: WriteSession {
    /// Execute one generated write. Abort on excess rows, never truncate.
    /// When remaining is zero, only a statement returning no records may succeed.
    fn execute_returning(
        &mut self,
        statement: &WriteStatement,
        remaining: usize,
    ) -> Result<RawRows, Self::Error>;

    /// Return inserted and updated rows within one shared limit across chunks.
    fn insert_all_returning<M: Model>(
        &mut self,
        rows: Vec<Insert<M>>,
        limit: PageLimit,
    ) -> Result<Vec<M>, WriteError<Self::Error>> {
        run_returning(self, Insert::batch_returning(rows)?, limit)
    }

    /// Return the new contents of every matching row.
    fn update_all_returning<M: Model>(
        &mut self,
        change: Update<M>,
        limit: PageLimit,
    ) -> Result<Vec<M>, WriteError<Self::Error>> {
        run_returning(self, [change.statement()?], limit)
    }

    /// Return the records removed by this scoped deletion.
    fn delete_all_returning<M: Model>(
        &mut self,
        change: Delete<M>,
        limit: PageLimit,
    ) -> Result<Vec<M>, WriteError<Self::Error>> {
        run_returning(self, [change.statement()?], limit)
    }
}

pub(crate) fn run_returning<M: Model, S: ReturningSession>(
    tx: &mut S,
    statements: impl IntoIterator<Item = WriteStatement>,
    limit: PageLimit,
) -> Result<Vec<M>, WriteError<S::Error>> {
    let mut result = Vec::new();
    for statement in statements {
        let remaining = limit.get() as usize - result.len();
        let rows = tx
            .execute_returning(&statement, remaining)
            .map_err(|error| classify::<S>(&statement.rules, error))?;
        if rows.len() > remaining {
            return Err(WriteError::TooManyRows);
        }
        for fields in rows {
            let row = result.len();
            result.push(M::from_row(&fields).map_err(|error| WriteError::DecodeAt { row, error })?);
        }
    }
    Ok(result)
}
