//! Driver contract shared by typed queries and explicit transactions.
//! A session must close or roll back an uncommitted transaction on drop.
use super::{
    BelongsTo, Dialect, FetchError, HasMany, Loaded, LoadedParents, Model, PageLimit, PreloadError,
    Query, RawRows, Select,
};

/// One open transaction. Statement text is supplied by trusted application code.
pub trait Session: Sized {
    type Error;
    fn query(
        &mut self,
        sql: &'static str,
        params: &[&[u8]],
        max: usize,
    ) -> Result<RawRows, Self::Error>;
    /// Read through this session so uncommitted writes are visible.
    fn all<M: Model>(&mut self, query: Select<M>) -> Result<Vec<M>, FetchError<Self::Error>>;
    fn commit(self) -> Result<(), Self::Error>;
    fn rollback(self) -> Result<(), Self::Error>;

    fn fetch<M: Model>(&mut self, query: Query<'_, M>) -> Result<Vec<M>, FetchError<Self::Error>> {
        query.fetch(|sql, params, max| self.query(sql, params, max))
    }
}

/// A failed commit may have an unknown outcome. No operation is replayed.
#[derive(Debug, PartialEq, Eq)]
pub enum TransactionError<E, D> {
    Begin(D),
    Operation(E),
    Rollback { operation: E, rollback: D },
    Commit(D),
}

/// Implement these three methods to connect a new driver. Return text fields
/// in projection order, preserve SQL NULL, and reject oversized results.
pub trait Database {
    type Error;
    type Tx: Session<Error = Self::Error>;
    fn dialect(&self) -> Dialect;
    fn select(&self, sql: &str, params: &[&[u8]], max: usize) -> Result<RawRows, Self::Error>;
    fn begin(&self) -> Result<Self::Tx, Self::Error>;

    fn all<M: Model>(&self, mut query: Select<M>) -> Result<Vec<M>, FetchError<Self::Error>> {
        query.with_dialect(self.dialect());
        query.fetch(|sql, params, max| self.select(sql, params, max))
    }

    /// Look up a unique record. Fetch up to two matches regardless of the
    /// original page size so a duplicate result cannot silently pass.
    fn optional<M: Model>(
        &self,
        mut query: Select<M>,
    ) -> Result<Option<M>, FetchError<Self::Error>> {
        query.with_limit(PageLimit::new(2).unwrap());
        let mut rows = self.all(query)?;
        if rows.len() > 1 {
            return Err(FetchError::TooManyRows {
                limit: 1,
                actual: rows.len(),
            });
        }
        Ok(rows.pop())
    }

    fn children<P: Model, C: Model>(
        &self,
        relationship: &HasMany<P, C>,
        parent: &P,
        mut query: Select<C>,
    ) -> Result<Vec<C>, PreloadError<Self::Error>> {
        query.with_dialect(self.dialect());
        relationship.preload(parent, query, |sql, params, max| {
            self.select(sql, params, max)
        })
    }

    /// Fetch one shared page of children grouped in input parent order.
    fn children_many<P: Model, C: Model>(
        &self,
        relationship: &HasMany<P, C>,
        parents: &[P],
        mut query: Select<C>,
    ) -> Result<Vec<Loaded<C>>, PreloadError<Self::Error>> {
        query.with_dialect(self.dialect());
        relationship.preload_many(parents, query, |sql, params, max| {
            self.select(sql, params, max)
        })
    }

    fn parents<C: Model, P: Model>(
        &self,
        relationship: &BelongsTo<C, P>,
        children: &[C],
        mut query: Select<P>,
    ) -> Result<LoadedParents<P>, PreloadError<Self::Error>> {
        query.with_dialect(self.dialect());
        relationship.preload_many(children, query, |sql, params, max| {
            self.select(sql, params, max)
        })
    }

    /// Commit on success, explicitly roll back a callback error, preserve both
    /// errors if rollback fails. A failed commit is never followed by a retry.
    fn transaction<T, E, F>(&self, op: F) -> Result<T, TransactionError<E, Self::Error>>
    where
        F: FnOnce(&mut Self::Tx) -> Result<T, E>,
    {
        let mut tx = self.begin().map_err(TransactionError::Begin)?;
        match op(&mut tx) {
            Ok(value) => {
                tx.commit().map_err(TransactionError::Commit)?;
                Ok(value)
            }
            Err(operation) => match tx.rollback() {
                Ok(()) => Err(TransactionError::Operation(operation)),
                Err(rollback) => Err(TransactionError::Rollback {
                    operation,
                    rollback,
                }),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Row, RowError, Table};
    use super::*;

    struct Count(i64);
    impl Model for Count {
        fn from_row(fields: &[Option<Vec<u8>>]) -> Result<Self, RowError> {
            Ok(Self(Row::new(fields, 1)?.i64(0)?))
        }
    }

    struct Fake(&'static str);
    impl Database for Fake {
        type Error = &'static str;
        type Tx = Fake;
        fn dialect(&self) -> Dialect {
            Dialect::Sqlite
        }
        fn select(&self, sql: &str, params: &[&[u8]], max: usize) -> Result<RawRows, Self::Error> {
            assert!(sql.ends_with("LIMIT ?1"));
            if self.0 == "duplicate" {
                assert!(params.len() == 1 && params[0] == b"2" && max == 2);
                return Ok(vec![vec![Some(b"1".to_vec())], vec![Some(b"2".to_vec())]]);
            }
            assert!(params.len() == 1 && params[0] == b"4" && max == 4);
            Ok(vec![vec![Some(b"-2".to_vec())]])
        }
        fn begin(&self) -> Result<Fake, Self::Error> {
            if self.0 == "begin" {
                Err("offline")
            } else {
                Ok(Fake(self.0))
            }
        }
    }
    impl Session for Fake {
        type Error = &'static str;
        fn query(
            &mut self,
            _: &'static str,
            _: &[&[u8]],
            _: usize,
        ) -> Result<RawRows, Self::Error> {
            Err("query")
        }
        fn all<M: Model>(&mut self, query: Select<M>) -> Result<Vec<M>, FetchError<Self::Error>> {
            Database::all(self, query)
        }
        fn commit(self) -> Result<(), Self::Error> {
            if self.0 == "commit" {
                Err("unknown")
            } else {
                Ok(())
            }
        }
        fn rollback(self) -> Result<(), Self::Error> {
            if self.0 == "rollback" {
                Err("closed")
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn driver_chooses_placeholders() {
        let table = Table::<Count>::new("main", "counts", &["value"]).unwrap();
        let query = Select::new(table, PageLimit::new(4).unwrap());
        assert_eq!(Database::all(&Fake(""), query).unwrap()[0].0, -2);
    }

    #[test]
    fn optional_detects_duplicates_even_on_a_single_row_page() {
        let table = Table::<Count>::new("main", "counts", &["value"]).unwrap();
        let query = Select::new(table, PageLimit::new(1).unwrap());
        assert!(matches!(
            Fake("duplicate").optional(query),
            Err(FetchError::TooManyRows {
                limit: 1,
                actual: 2
            })
        ));
    }

    #[test]
    fn transaction_failure_stages_remain_distinct() {
        let attempt = |mode, result: Result<i32, i32>| Fake(mode).transaction(|_| result);
        assert_eq!(attempt("", Ok(5)), Ok(5));
        assert_eq!(
            attempt("begin", Ok(5)),
            Err(TransactionError::Begin("offline"))
        );
        assert_eq!(
            attempt("commit", Ok(5)),
            Err(TransactionError::Commit("unknown"))
        );
        assert_eq!(attempt("", Err(9)), Err(TransactionError::Operation(9)));
        assert_eq!(
            attempt("rollback", Err(9)),
            Err(TransactionError::Rollback {
                operation: 9,
                rollback: "closed"
            })
        );
    }
}
