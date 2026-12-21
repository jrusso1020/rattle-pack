//! PostgreSQL row locks can only be requested on a live transaction.
use super::{Error, PgTransaction};
use pack_model::database::{LockingSession, Session};
use pack_model::{Dialect, FetchError, LinkSession, Model, RawRows, Select};

/// The row lock and wait policy for a single typed SELECT.
/// By default a conflicting row lock waits for release or timeout.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowLock {
    strength: &'static str,
    wait: &'static str,
}

impl RowLock {
    fn new(strength: &'static str) -> Self {
        Self { strength, wait: "" }
    }

    /// Block all other row locks, updates and deletes.
    pub fn for_update() -> Self {
        Self::new("UPDATE")
    }

    /// Permit concurrent key-share locks.
    pub fn for_no_key_update() -> Self {
        Self::new("NO KEY UPDATE")
    }

    /// Permit other readers to take share and key-share locks.
    pub fn for_share() -> Self {
        Self::new("SHARE")
    }

    /// Protect against deletion and changes to key columns.
    pub fn for_key_share() -> Self {
        Self::new("KEY SHARE")
    }

    /// Fail with [Error::LockNotAvailable] on a conflicting row lock.
    pub fn nowait(self) -> Self {
        Self {
            wait: " NOWAIT",
            ..self
        }
    }

    /// Omit unavailable rows. Suitable for competing queue consumers.
    pub fn skip_locked(self) -> Self {
        Self {
            wait: " SKIP LOCKED",
            ..self
        }
    }

    fn fetch<M: Model>(
        self,
        mut query: Select<M>,
        execute: impl FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, Error>,
    ) -> Result<Vec<M>, FetchError<Error>> {
        query.with_dialect(Dialect::Postgres);
        query.fetch(|sql, params, cap| {
            let sql = format!("{sql} FOR {}{}", self.strength, self.wait);
            execute(&sql, params, cap)
        })
    }
}

impl LinkSession for PgTransaction {
    fn replacement_lock(&mut self) -> Result<Option<RowLock>, Error> {
        // Check the live transaction, including any session-level defaults.
        let rows = self.query(
            "SELECT current_setting('transaction_isolation') = 'read committed'",
            &[],
            1,
        )?;
        Ok((rows == [vec![Some(b"t".to_vec())]]).then(RowLock::for_update))
    }
}

impl LockingSession for PgTransaction {
    type Lock = RowLock;

    fn lock<M: Model>(
        &mut self,
        query: Select<M>,
        mode: RowLock,
    ) -> Result<Vec<M>, FetchError<Error>> {
        mode.fetch(query, |sql, params, cap| self.select(sql, params, cap))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{model, BuildError, Id, Order, PageLimit, Text};

    model! {
        #[derive(Debug, PartialEq, Eq)]
        struct Job("jobs") {
            id: Id,
            queue: Text(16) => "queue_name",
        }
    }

    fn ready() -> Result<Select<Job>, BuildError> {
        let mut query = Job::select(PageLimit::new(2).unwrap())?;
        query.with_dialect(Dialect::Sqlite);
        query.eq(&Job::queue()?, &Text::parse(b"Sam's $1", 16).unwrap())?;
        query.order_by(&Job::id()?, Order::Asc)?;
        Ok(query)
    }

    #[test]
    fn locked_reads_preserve_scope_and_add_one_fixed_clause_after_the_limit() {
        for (lock, strength) in [
            (RowLock::for_update(), "UPDATE"),
            (RowLock::for_no_key_update(), "NO KEY UPDATE"),
            (RowLock::for_share(), "SHARE"),
            (RowLock::for_key_share(), "KEY SHARE"),
        ] {
            for (mode, suffix) in [
                (lock, ""),
                (lock.nowait(), " NOWAIT"),
                (lock.skip_locked(), " SKIP LOCKED"),
            ] {
                let rows = mode.fetch(ready().unwrap(), |sql, params, cap| {
                    assert_eq!(sql, format!(r#"SELECT "id", "queue_name" FROM "public"."jobs" WHERE "queue_name" = $1 ORDER BY "id" ASC LIMIT $2 FOR {strength}{suffix}"#));
                    assert_eq!(params, [b"Sam's $1".as_slice(), b"2"]);
                    assert_eq!(cap, 2);
                    Ok(vec![vec![Some(b"7".to_vec()), Some(b"Sam's $1".to_vec())]])
                }).unwrap();
                assert_eq!(rows[0].id.get(), 7);
            }
        }
    }

    #[test]
    fn locked_reads_retain_decode_limit_and_adapter_errors() {
        let lock = RowLock::for_update();
        let query = || ready().unwrap();
        assert!(matches!(
            lock.fetch(query(), |_, _, _| Ok(vec![vec![]])),
            Err(FetchError::Decode { row: 0, .. })
        ));
        assert_eq!(
            lock.fetch(query(), |_, _, _| Ok(vec![vec![]; 3])),
            Err(FetchError::TooManyRows {
                limit: 2,
                actual: 3
            })
        );
        assert_eq!(
            lock.fetch(query(), |_, _, _| Err(Error::LockNotAvailable)),
            Err(FetchError::Adapter(Error::LockNotAvailable))
        );
    }
}
