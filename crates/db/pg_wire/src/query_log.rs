//! Bounded diagnostics for one client or a group of related clients.

use super::{Constraint, Error, Row};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// A logical driver operation. Static SQL is deliberately opaque.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryKind {
    Select,
    Insert,
    Update,
    Delete,
    Statement,
    Create,
    Explain,
    Stream,
    Begin,
    Commit,
    Rollback,
    Savepoint,
    RollbackTo,
    Release,
    SetLockTimeout,
    SetStatementTimeout,
    CheckConstraints,
}

/// Only fixed categories cross the diagnostics boundary. No server text,
/// object identities, parameters or statement text are retained.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryOutcome {
    Success,
    InvalidInput,
    Unavailable,
    PoolTimeout,
    PoolQueueFull,
    UnsupportedAuthentication,
    Rejected,
    Constraint(Constraint),
    SerializationFailure,
    Deadlock,
    LockNotAvailable,
    QueryCanceled,
    Protocol,
    TooManyRows,
    TransactionAborted,
    UnknownOutcome,
}

impl From<&Error> for QueryOutcome {
    fn from(error: &Error) -> Self {
        match error {
            Error::InvalidInput => Self::InvalidInput,
            Error::Unavailable => Self::Unavailable,
            Error::PoolTimeout => Self::PoolTimeout,
            Error::PoolQueueFull => Self::PoolQueueFull,
            Error::UnsupportedAuthentication => Self::UnsupportedAuthentication,
            Error::Rejected => Self::Rejected,
            Error::Constraint(v) => Self::Constraint(v.kind),
            Error::SerializationFailure => Self::SerializationFailure,
            Error::Deadlock => Self::Deadlock,
            Error::LockNotAvailable => Self::LockNotAvailable,
            Error::QueryCanceled => Self::QueryCanceled,
            Error::Protocol => Self::Protocol,
            Error::TooManyRows => Self::TooManyRows,
            Error::TransactionAborted => Self::TransactionAborted,
            Error::UnknownOutcome => Self::UnknownOutcome,
        }
    }
}

/// A completed driver call, before model decoding or application validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueryEvent {
    pub kind: QueryKind,
    pub outcome: QueryOutcome,
    /// Local to this log. Standalone calls have no explicit transaction.
    pub transaction: Option<u64>,
    /// Includes checkout, connection setup, cleanup and time spent visiting stream rows.
    pub elapsed: Duration,
    /// Returned, visited or affected rows on success. Absent for controls and errors.
    pub rows: Option<u64>,
}

/// The retained events in recording order and the number overwritten since
/// the previous drain. Check dropped before asserting exact query counts.
#[derive(Debug)]
pub struct QueryBatch {
    pub events: Vec<QueryEvent>,
    pub dropped: u64,
}

struct Buffer {
    limit: usize,
    events: VecDeque<QueryEvent>,
    dropped: u64,
    next_id: u64,
}

/// An opt-in bounded recorder. Clones share one buffer. Drain regularly
/// from the application that owns the log. No external subscriber runs on IO.
#[derive(Clone)]
pub struct QueryLog(Arc<Mutex<Buffer>>);

impl QueryLog {
    /// Keep the most recent 1 to 4096 events. Reject other capacities.
    pub fn new(capacity: usize) -> Option<Self> {
        if !(1..=4096).contains(&capacity) {
            return None;
        }
        Some(Self(Arc::new(Mutex::new(Buffer {
            limit: capacity,
            events: VecDeque::new(),
            dropped: 0,
            next_id: 1,
        }))))
    }

    fn buffer(&self) -> MutexGuard<'_, Buffer> {
        self.0.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    /// Atomically take the retained events and reset the overwrite count.
    pub fn drain(&self) -> QueryBatch {
        let (events, dropped) = {
            let mut buffer = self.buffer();
            (
                std::mem::take(&mut buffer.events),
                std::mem::take(&mut buffer.dropped),
            )
        };
        QueryBatch {
            events: events.into(),
            dropped,
        }
    }

    fn push(&self, event: QueryEvent) {
        let mut buffer = self.buffer();
        if buffer.events.len() == buffer.limit {
            buffer.events.pop_front();
            buffer.dropped = buffer.dropped.saturating_add(1);
        }
        buffer.events.push_back(event);
    }
}

#[derive(Default, Clone)]
pub(super) struct Trace {
    log: Option<QueryLog>,
    transaction: Option<u64>,
}

impl Trace {
    pub(super) fn new(log: &QueryLog) -> Self {
        Self {
            log: Some(log.clone()),
            transaction: None,
        }
    }

    pub(super) fn transaction(&self) -> Self {
        let transaction = self.log.as_ref().map(|log| {
            let mut buffer = log.buffer();
            let id = buffer.next_id;
            buffer.next_id = id.wrapping_add(1);
            id
        });
        Self {
            log: self.log.clone(),
            transaction,
        }
    }

    pub(super) fn start(&self, kind: QueryKind) -> Timer {
        Timer(
            self.log
                .as_ref()
                .map(|log| (log.clone(), self.transaction, kind, Instant::now())),
        )
    }
}

pub(super) struct Timer(Option<(QueryLog, Option<u64>, QueryKind, Instant)>);

impl Timer {
    pub(super) fn rows(self, result: Result<Vec<Row>, Error>) -> Result<Vec<Row>, Error> {
        self.finish(result, |rows| Some(rows.len() as u64))
    }

    pub(super) fn finish<T>(
        self,
        result: Result<T, Error>,
        count: impl FnOnce(&T) -> Option<u64>,
    ) -> Result<T, Error> {
        if let Some((log, transaction, kind, start)) = self.0 {
            let elapsed = start.elapsed();
            let (outcome, rows) = match &result {
                Ok(value) => (QueryOutcome::Success, count(value)),
                Err(error) => (QueryOutcome::from(error), None),
            };
            log.push(QueryEvent {
                kind,
                outcome,
                transaction,
                elapsed,
                rows,
            });
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_log_preserves_transaction_identity_across_drains() {
        assert!(QueryLog::new(0).is_none());
        assert!(QueryLog::new(4097).is_none());
        let log = QueryLog::new(2).unwrap();
        let source = Trace::new(&log);
        let tx = source.transaction();
        tx.start(QueryKind::Begin).finish(Ok(()), |_| None).unwrap();
        let first = log.drain().events[0].transaction.unwrap();
        for count in 0..4 {
            tx.start(QueryKind::Update)
                .finish(Ok(count), |n| Some(*n))
                .unwrap();
        }
        let batch = log.clone().drain();
        assert_eq!(batch.dropped, 2);
        assert_eq!(batch.events.len(), 2);
        assert_eq!(batch.events[0].rows, Some(2));
        assert_eq!(batch.events[1].rows, Some(3));
        assert_eq!(batch.events[0].transaction, Some(first));
        source
            .transaction()
            .start(QueryKind::Begin)
            .finish(Ok(()), |_| None)
            .unwrap();
        let next = log.drain();
        assert_eq!(next.dropped, 0);
        assert_ne!(next.events[0].transaction.unwrap(), first);
        assert!(log.drain().events.is_empty());
    }

    #[test]
    fn constraint_identity_survives_for_the_caller_only() {
        let log = QueryLog::new(1).unwrap();
        let mut violation = super::super::Violation::new(Constraint::Unique);
        violation.identity = Some([
            b"private_schema".to_vec(),
            b"private_table".to_vec(),
            b"private_name".to_vec(),
        ]);
        let result = Trace::new(&log)
            .start(QueryKind::Insert)
            .rows(Err(Error::Constraint(violation)));
        assert!(matches!(result, Err(Error::Constraint(v))
            if v.matches("private_schema", "private_table", "private_name")));
        let batch = log.drain();
        assert_eq!(
            batch.events[0].outcome,
            QueryOutcome::Constraint(Constraint::Unique)
        );
        assert_eq!(batch.events[0].rows, None);
        assert_eq!(batch.events[0].transaction, None);
        assert!(!format!("{batch:?}").contains("private"));
    }
}
