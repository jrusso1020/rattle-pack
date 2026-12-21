//! PostgreSQL sessions, migration rendering and errors for local development.
mod migration;
mod schema;
pub use schema::PostgresSchema;

use pack_model::database::{Database, Session};
use pack_model::{
    BulkSession, BulkStatement, ConstraintKind, Dialect, FetchError, Model, RawRows,
    ReturningSession, Select, WriteSession, WriteStatement,
};
pub use pack_pg_wire::{Constraint, Error, Violation};
use pack_pg_wire::{LocalRepo, Transaction};

/// Private IPv4 loopback, trust authentication only. No connections are pooled.
pub struct Postgres<'a>(LocalRepo<'a>);

impl<'a> Postgres<'a> {
    pub fn new(port: u16, database: &'a str, user: &'a str) -> Result<Self, Error> {
        Ok(Self(LocalRepo::new(port, database, user)?))
    }
}

/// A single PostgreSQL transaction. Closing the socket discards pending work.
pub struct PgTransaction(Transaction);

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

impl Session for PgTransaction {
    type Error = Error;
    fn query(&mut self, sql: &'static str, params: &[&[u8]], max: usize) -> Result<RawRows, Error> {
        self.0.query_many(sql, params, max)
    }
    fn all<M: Model>(&mut self, mut query: Select<M>) -> Result<Vec<M>, FetchError<Error>> {
        query.with_dialect(Dialect::Postgres);
        query.fetch(|sql, params, max| self.0.select(sql, params, max))
    }
    fn commit(self) -> Result<(), Error> {
        self.0.commit()
    }
    fn rollback(self) -> Result<(), Error> {
        self.0.rollback()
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
        assert!(db.select("DELETE FROM notes", &[], 1) == Err(Error::InvalidInput));
    }
}
