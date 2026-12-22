//! PostgreSQL sessions, migration rendering and errors for local development.
pub mod catalog;
pub mod cli;
pub mod dump;
mod explain;
pub use explain::{ExplainError, PlanKind, QueryPlan};
mod locking;
mod migration;
mod schema;
pub use locking::RowLock;
pub use schema::{ConcurrentIndexError, PostgresSchema};

use super::savepoint;
use pack_model::database::{
    Database, SandboxSession, SavepointError, SavepointSession, Session, StreamingSession,
    TransactionIsolation,
};
use pack_model::{
    BulkSession, BulkStatement, ConstraintKind, Dialect, PageLimit, RawRow, RawRows,
    ReturningSession, WriteSession, WriteStatement,
};
pub use pack_pg_wire::{
    CancelToken, Constraint, Error, Isolation, PoolOptions, PoolStats, QueryBatch, QueryEvent,
    QueryKind, QueryLog, QueryOutcome, Violation,
};
use pack_pg_wire::{LocalRepo, Transaction};

/// Clones share any configured pool. The default constructor uses trusted loopback.
#[derive(Clone)]
pub struct Postgres<'a>(LocalRepo<'a>);

impl<'a> Postgres<'a> {
    pub fn new(port: u16, database: &'a str, user: &'a str) -> Result<Self, Error> {
        Ok(Self(LocalRepo::new(port, database, user)?))
    }

    /// Connect through a trusted local PostgreSQL TLS proxy on an absolute,
    /// private Unix socket path. The proxy must verify the server identity
    /// and provide a client certificate. PostgreSQL must require cert auth.
    /// No TLS runs on the local Unix socket. No TCP fallback is attempted.
    #[cfg(unix)]
    pub fn via_mtls_proxy(socket: &str, database: &'a str, user: &'a str) -> Result<Self, Error> {
        Ok(Self(LocalRepo::via_mtls_proxy(socket, database, user)?))
    }

    /// Create a client with its own lazy pool of 1 to 64 connections.
    /// The wait budget covers capacity only. Zero fails fast when busy.
    /// Clones and clients derived with logging or caching share this pool.
    pub fn with_pool(&self, capacity: usize, wait: std::time::Duration) -> Result<Self, Error> {
        Ok(Self(self.0.with_pool(capacity, wait)?))
    }

    /// Create a client with a new pool and the supplied checkout and idle limits.
    pub fn with_pool_options(&self, options: PoolOptions) -> Result<Self, Error> {
        Ok(Self(self.0.with_pool_options(options)?))
    }

    /// Snapshot of this client's pool, or None for a client without pooling.
    pub fn pool_stats(&self) -> Option<PoolStats> {
        self.0.pool_stats()
    }

    /// Reuse up to 64 generated statements on each transaction connection.
    /// Capacity zero (the default) keeps unnamed statements. The returned
    /// client preserves the query log and leaves the original client unchanged.
    pub fn with_statement_cache(&self, capacity: usize) -> Result<Self, Error> {
        Ok(Self(self.0.with_statement_cache(capacity)?))
    }

    /// Retain 1 to 64 generated statements per physical connection across
    /// transactions on an existing pool. Use only with a stable, trusted
    /// schema and role. Standalone operations clear retained statements.
    pub fn with_pooled_statement_cache(&self, capacity: usize) -> Result<Self, Error> {
        Ok(Self(self.0.with_pooled_statement_cache(capacity)?))
    }

    /// Return a client that reports a new [CancelToken] for each standalone
    /// operation or transaction. Clones share the listener and existing pool.
    /// The listener holds a checkout. Forward the token and return promptly.
    pub fn with_cancel_listener(
        &self,
        listener: impl Fn(CancelToken) + Send + Sync + 'static,
    ) -> Self {
        Self(self.0.with_cancel_listener(listener))
    }

    /// Return a client that records bounded diagnostics for new calls and
    /// transactions. The original client keeps its current settings.
    pub fn with_query_log(&self, log: &QueryLog) -> Self {
        Self(self.0.with_query_log(log))
    }
}

/// A single PostgreSQL transaction. Closing the socket discards pending work.
pub struct PgTransaction(Transaction);

impl PgTransaction {
    /// Obtain a handle for [CancelToken::cancel_query] on another thread.
    /// A cancellation attempt requires full rollback and retires this socket.
    pub fn cancel_token(&mut self) -> Result<CancelToken, Error> {
        self.0.cancel_token()
    }

    /// Set a transaction-local timeout for each attempted lock acquisition.
    /// Accepts whole milliseconds from 1 to 2999, below the driver's I/O timeout.
    pub fn set_lock_timeout(&mut self, timeout: std::time::Duration) -> Result<(), Error> {
        self.0.set_lock_timeout(timeout)
    }

    /// Set the server budget for each subsequent statement in this transaction.
    /// Accepts whole milliseconds from 1 to 2999. PostgreSQL reports a timeout
    /// or external cancellation as [Error::QueryCanceled].
    pub fn set_statement_timeout(&mut self, timeout: std::time::Duration) -> Result<(), Error> {
        self.0.set_statement_timeout(timeout)
    }
}

impl Database for Postgres<'_> {
    type Error = Error;
    type Tx = PgTransaction;
    fn dialect(&self) -> Dialect {
        Dialect::Postgres
    }
    fn select(&self, sql: &str, params: &[&[u8]], max: usize) -> Result<RawRows, Error> {
        self.0.select(sql, params, max)
    }
    fn begin(&self) -> Result<PgTransaction, Error> {
        Ok(PgTransaction(self.0.begin()?))
    }
}

impl TransactionIsolation for Postgres<'_> {
    type Level = Isolation;

    fn begin_at(&self, level: Isolation) -> Result<PgTransaction, Error> {
        Ok(PgTransaction(self.0.begin_at(level)?))
    }
}

impl Session for PgTransaction {
    type Error = Error;
    fn query(&mut self, sql: &'static str, params: &[&[u8]], max: usize) -> Result<RawRows, Error> {
        self.0.query_many(sql, params, max)
    }
    fn dialect(&self) -> Dialect {
        Dialect::Postgres
    }
    fn select(&mut self, sql: &str, params: &[&[u8]], max: usize) -> Result<RawRows, Error> {
        self.0.select(sql, params, max)
    }
    fn commit_rejected(error: &Error) -> bool {
        matches!(
            error,
            Error::Constraint(_)
                | Error::Rejected
                | Error::SerializationFailure
                | Error::Deadlock
                | Error::LockNotAvailable
                | Error::QueryCanceled
        )
    }
    fn commit(self) -> Result<(), Error> {
        self.0.commit()
    }
    fn rollback(self) -> Result<(), Error> {
        self.0.rollback()
    }
}

impl SandboxSession for PgTransaction {
    fn check_constraints(&mut self) -> Result<(), Error> {
        self.0.check_constraints()
    }
}

impl StreamingSession for PgTransaction {
    fn stream_select<B>(
        &mut self,
        sql: &str,
        params: &[&[u8]],
        size: PageLimit,
        visit: impl FnMut(RawRow) -> std::ops::ControlFlow<B>,
    ) -> Result<std::ops::ControlFlow<B>, Error> {
        self.0
            .stream_select(sql, params, size.get() as usize, visit)
    }
}

impl savepoint::Control for PgTransaction {
    type Error = Error;
    fn begin(&mut self) -> Result<(), Error> {
        self.0.begin_savepoint()
    }
    fn rewind(&mut self) -> Result<(), Error> {
        self.0.rollback_to_savepoint()
    }
    fn release(&mut self) -> Result<(), Error> {
        self.0.release_savepoint()
    }
    fn require_rollback(&mut self) {
        self.0.require_rollback();
    }
}

impl SavepointSession for PgTransaction {
    fn savepoint<T, E, F>(&mut self, op: F) -> Result<T, SavepointError<E, Error>>
    where
        F: FnOnce(&mut Self) -> Result<T, E>,
    {
        savepoint::run(self, op)
    }
}

impl WriteSession for PgTransaction {
    fn matches_constraint(
        error: &Error,
        kind: ConstraintKind,
        schema: &str,
        table: &str,
        name: &str,
    ) -> bool {
        let Error::Constraint(violation) = error else {
            return false;
        };
        let expected = match kind {
            ConstraintKind::Unique => Constraint::Unique,
            ConstraintKind::ForeignKey => Constraint::ForeignKey,
            ConstraintKind::Check => Constraint::Check,
            ConstraintKind::Exclusion => Constraint::Exclusion,
        };
        violation.kind == expected && violation.matches(schema, table, name)
    }

    fn execute_write(&mut self, statement: &WriteStatement) -> Result<RawRows, Error> {
        let params: Vec<Option<&[u8]>> =
            statement.bindings().iter().map(|v| v.as_deref()).collect();
        self.0.write_returning(statement.sql(), &params)
    }
}

impl BulkSession for PgTransaction {
    fn execute_bulk(&mut self, statement: &BulkStatement) -> Result<u64, Error> {
        let params: Vec<_> = statement.bindings().iter().map(|v| v.as_deref()).collect();
        self.0.write_count(statement.sql(), &params)
    }
}

impl ReturningSession for PgTransaction {
    fn execute_returning(
        &mut self,
        statement: &WriteStatement,
        remaining: usize,
    ) -> Result<RawRows, Error> {
        let params: Vec<_> = statement.bindings().iter().map(|v| v.as_deref()).collect();
        self.0
            .write_returning_many(statement.sql(), &params, remaining)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn driver_keeps_local_validation() {
        assert!(Postgres::new(5432, "pack", "").is_err());
        let db = Postgres::new(5432, "pack", "pack_app").unwrap();
        assert!(db.dialect() == Dialect::Postgres);
        assert!(db
            .with_statement_cache(64)
            .unwrap()
            .with_statement_cache(0)
            .is_ok());
        assert!(matches!(
            db.with_statement_cache(65),
            Err(Error::InvalidInput)
        ));
        assert!(db.select("DELETE FROM notes", &[], 1) == Err(Error::InvalidInput));
    }
}
