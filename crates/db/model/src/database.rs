//! Driver contract shared by typed queries and explicit transactions.
//! A session must close or roll back an uncommitted transaction on drop.
mod callbacks;
pub use callbacks::{CallbackError, CallbackTransaction, TransactionReport};

mod plan;
pub use plan::{PlanError, PlanResult, PlanSteps, TransactionPlan};

use super::key::TupleKey;
use super::migration::{self, Migration, MigrationResult, MigrationSession, Target};
use super::write::{
    run_batch, run_returning, BulkResult, BulkSession, CheckedWriteResult, Conflict,
    CreationResult, Delete, Insert, Lookup, ReturningResult, ReturningSession, Update, WriteError,
    WriteResult, WriteSession,
};
use super::{
    Aggregates, AssociationKey, BatchCursor, BelongsTo, CursorKey, Dialect, Entity, FetchError,
    Fields, ForeignKey, GroupBy, GroupedRows, HasMany, HasOne, KeyedBelongsTo, KeyedHasMany,
    Loaded, LoadedParents, LoadedThrough, Model, OptionalQuery, PageLimit, Pluck, PreloadError,
    Projection, Query, RawRow, RawRows, ReadQuery, Select, Through,
};
use std::ops::ControlFlow;

/// One group per requested owner in input order, including empty groups.
pub type ChildGroups<C, K> = Vec<Loaded<C, K>>;

/// A typed batch traversal shared by single and composite associations.
#[doc(hidden)]
pub trait BatchLoad<S: Model, T: Model, O> {
    fn load_batch<E, F>(
        &self,
        records: &[S],
        query: Select<T>,
        execute: F,
    ) -> Result<O, PreloadError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>;
}

macro_rules! batch_load {
    ($relation:ty, $output:ty, $model:ident, $($k:ident : $bound:path),+) => {
        impl<S: $model, T: $model, $($k: $bound),+> BatchLoad<S, T, $output> for $relation {
            fn load_batch<E, F>(&self, records: &[S], query: Select<T>, execute: F)
                -> Result<$output, PreloadError<E>>
            where
                F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
            {
                self.preload_many(records, query, execute)
            }
        }
    }
}
batch_load!(HasMany<S, T, K>, ChildGroups<T, K::Key>, Model, K: ForeignKey);
batch_load!(BelongsTo<S, T, K>, LoadedParents<T, K::Link>, Model, K: ForeignKey);
batch_load!(KeyedHasMany<S, T, K>, ChildGroups<T, K::Value>, Entity, K: TupleKey<S, T>);
batch_load!(KeyedBelongsTo<S, T, K>, LoadedParents<T, <K::Last as ForeignKey>::Link>, Entity, K: TupleKey<T, S>);

pub(super) fn unique<T, E>(mut rows: Vec<T>) -> Result<Option<T>, FetchError<E>> {
    if rows.len() > 1 {
        return Err(FetchError::TooManyRows {
            limit: 1,
            actual: rows.len(),
        });
    }
    Ok(rows.pop())
}

// Database borrows a connection factory. Session borrows one connection
// mutably. Both must expose exactly the same generated read semantics.
macro_rules! read_methods {
    ($($access:ident)?) => {
        /// Read records in the requested order and page.
        fn all<Q: ReadQuery>(&$($access)? self, query: Q) -> Result<Vec<Q::Output>, FetchError<Self::Error>> {
            if !self.supports_binary_transport() {
                return query.run(self.dialect(), |sql, params, max| self.select(sql, params, max));
            }
            query.run_typed(self.dialect(), true, |sql, params, typed, formats, max| self.select_typed(sql, params, typed, formats, max))
        }

        /// Read zero or one record, checking for a second match even on a one-row page.
        /// Preloads check parents before loading children. Joins count matching rows.
        fn optional<M>(&$($access)? self, query: impl OptionalQuery<Output = M>) -> Result<Option<M>, FetchError<Self::Error>> {
            query.run_optional(self.dialect(), |sql, params, max| self.select(sql, params, max))
        }

        /// Read one field or a tuple of fields per row, preserving the page and order.
        fn pluck<M: Model, P: Projection<M, Fields>>(
            &$($access)? self,
            query: impl Into<Pluck<M>>,
            fields: P,
        ) -> Result<Vec<P::Output>, FetchError<Self::Error>> {
            query.into().fetch(fields, self.dialect(), |sql, params, max| self.select(sql, params, max))
        }

        /// Like optional, read at most one match and reject duplicates even on a one-row page.
        fn pluck_one<M: Model, P: Projection<M, Fields>>(
            &$($access)? self,
            mut query: Select<M>,
            fields: P,
        ) -> Result<Option<P::Output>, FetchError<Self::Error>> {
            query.with_limit(PageLimit::new(2).unwrap());
            unique(self.pluck(query, fields)?)
        }

        /// Read the first projection in an explicit order. Include a unique tie breaker.
        fn pick<M: Model, P: Projection<M, Fields>>(
            &$($access)? self,
            query: Select<M>,
            fields: P,
        ) -> Result<Option<P::Output>, FetchError<Self::Error>> {
            Ok(self.pluck(query.endpoint(false)?, fields)?.pop())
        }

        /// Calculate one or more aggregates over the ordered, limited page.
        fn aggregate<M: Model, P: Projection<M, Aggregates>>(
            &$($access)? self,
            mut query: Select<M>,
            fields: P,
        ) -> Result<P::Output, FetchError<Self::Error>> {
            query.with_dialect(self.dialect());
            query.fetch_aggregate(fields, true, |sql, params, max| self.select(sql, params, max))
        }

        /// Calculate over the entire filtered scope, ignoring ordering and the limit.
        fn aggregate_all<M: Model, P: Projection<M, Aggregates>>(
            &$($access)? self,
            mut query: Select<M>,
            fields: P,
        ) -> Result<P::Output, FetchError<Self::Error>> {
            query.with_dialect(self.dialect());
            query.fetch_aggregate(fields, false, |sql, params, max| self.select(sql, params, max))
        }

        /// Return a bounded page of group keys and their calculated values.
        /// After a join, group keys belong to the left model and measures to the right.
        fn grouped<M: Model, K: Projection<M, Fields>, A: Projection<R, Aggregates>, R: Model>(
            &$($access)? self,
            query: GroupBy<M, K, R>,
            measures: A,
        ) -> Result<GroupedRows<K::Output, A::Output>, FetchError<Self::Error>> {
            query.fetch(measures, self.dialect(), |sql, params, max| self.select(sql, params, max))
        }

        /// Fetch one page, advancing the cursor only after full validation.
        /// None means the scan has ended. Later calls then perform no I/O.
        fn next_batch<M: Model, K: CursorKey<M>>(&$($access)? self, cursor: &mut BatchCursor<M, K>) -> Result<Option<Vec<M>>, FetchError<Self::Error>> {
            cursor.fetch(self.dialect(), |sql, params, max| self.select(sql, params, max))
        }

        /// Count rows in this page, preserving its limit.
        fn count<M: Model>(&$($access)? self, mut query: Select<M>) -> Result<u64, FetchError<Self::Error>> {
            query.with_dialect(self.dialect());
            query.fetch_count(true, |sql, params, max| self.select(sql, params, max))
        }

        /// Count all matching rows, preserving filters and ignoring the page limit.
        fn count_all<M: Model>(
            &$($access)? self,
            mut query: Select<M>,
        ) -> Result<u64, FetchError<Self::Error>> {
            query.with_dialect(self.dialect());
            query.fetch_count(false, |sql, params, max| self.select(sql, params, max))
        }

        /// Test for a match without loading a record.
        fn exists<M: Model>(&$($access)? self, mut query: Select<M>) -> Result<bool, FetchError<Self::Error>> {
            query.with_dialect(self.dialect());
            query.fetch_exists(|sql, params, max| self.select(sql, params, max))
        }

        /// First matching record in explicit order. Include a unique tie breaker.
        fn first<M: Model>(&$($access)? self, query: Select<M>) -> Result<Option<M>, FetchError<Self::Error>> {
            Ok(self.all(query.endpoint(false)?)?.pop())
        }

        /// Last match across all pages. Reverse every explicit ordering term.
        fn last<M: Model>(&$($access)? self, query: Select<M>) -> Result<Option<M>, FetchError<Self::Error>> {
            Ok(self.all(query.endpoint(true)?)?.pop())
        }
    };
}

/// One open transaction. Statement text is supplied by trusted application code.
pub trait Session: Sized {
    type Error;
    /// Explicit adapter capability; legacy adapters keep Binary rejection.
    fn supports_binary_transport(&self) -> bool {
        false
    }
    fn select_typed(
        &mut self,
        sql: &str,
        legacy: &[&[u8]],
        _typed: &[super::TransportValue],
        _formats: &[super::TransportKind],
        max: usize,
    ) -> Result<RawRows, Self::Error> {
        self.select(sql, legacy, max)
    }
    fn query(
        &mut self,
        sql: &'static str,
        params: &[&[u8]],
        max: usize,
    ) -> Result<RawRows, Self::Error>;
    /// Placeholder syntax for generated reads.
    fn dialect(&self) -> Dialect;
    /// Execute a trusted renderer's SELECT on this session with a hard row cap.
    /// Never supply request text as SQL.
    fn select(&mut self, sql: &str, params: &[&[u8]], max: usize) -> Result<RawRows, Self::Error>;

    read_methods!(mut);

    /// True only for definitive commit rejection with no committed changes.
    /// Never opt in for transport errors or an uncertain outcome.
    fn commit_rejected(_error: &Self::Error) -> bool {
        false
    }

    fn commit(self) -> Result<(), Self::Error>;
    fn rollback(self) -> Result<(), Self::Error>;

    fn fetch<M: Model>(&mut self, query: Query<'_, M>) -> Result<Vec<M>, FetchError<Self::Error>> {
        query.fetch_with_dialect(self.dialect(), |sql, params, max| {
            self.query(sql, params, max)
        })
    }
}

/// A transaction that can visit a filtered selection in bounded fetches.
/// Each stream borrows the session until the driver confirms cleanup.
pub trait StreamingSession: Session {
    /// Visit the entire filtered scope in query order. The page limit controls
    /// rows per fetch. Return ControlFlow::Break(value) to stop early.
    fn stream_all<M: Model, B>(
        &mut self,
        query: Select<M>,
        visit: impl FnMut(M) -> ControlFlow<B>,
    ) -> Result<ControlFlow<B>, FetchError<Self::Error>> {
        let fields = query.whole_projection();
        self.stream_fields(query, fields, visit)
    }

    /// Like stream_all, decoding only the selected fields of each visited row.
    fn stream_fields<M: Model, P: Projection<M, Fields>, B>(
        &mut self,
        query: Select<M>,
        fields: P,
        visit: impl FnMut(P::Output) -> ControlFlow<B>,
    ) -> Result<ControlFlow<B>, FetchError<Self::Error>> {
        query.stream_fields(self, fields, visit)
    }

    /// Driver hook for trusted generated SELECTs. Never use request text as SQL.
    /// On Break, stop calling the visitor and close before returning its value.
    fn stream_select<B>(
        &mut self,
        sql: &str,
        params: &[&[u8]],
        size: PageLimit,
        visit: impl FnMut(RawRow) -> ControlFlow<B>,
    ) -> Result<ControlFlow<B>, Self::Error>;
}

/// Optional locking reads on an open transaction. Drivers choose their supported lock modes.
pub trait LockingSession: Session {
    type Lock;

    /// Lock and decode a page of matching rows. Hold locks through the protected writes.
    fn lock<M: Model>(
        &mut self,
        query: Select<M>,
        mode: Self::Lock,
    ) -> Result<Vec<M>, FetchError<Self::Error>>;

    /// Lock at most one row in explicit order. Include a unique tie breaker.
    fn lock_first<M: Model>(
        &mut self,
        query: Select<M>,
        mode: Self::Lock,
    ) -> Result<Option<M>, FetchError<Self::Error>> {
        Ok(self.lock(query.endpoint(false)?, mode)?.pop())
    }
}

/// Only Operation confirms that both rollback to the mark and release succeeded.
/// Propagate all other failures to the outer transaction.
#[derive(Debug, PartialEq, Eq)]
pub enum SavepointError<E, D> {
    Begin(D),
    Operation(E),
    Rollback {
        operation: E,
        rollback: Box<D>,
    },
    Release {
        operation: Option<E>,
        release: Box<D>,
    },
}

/// Optional nested work on the current transaction. Release never commits.
/// Return an error from the callback to undo all its changes, including
/// successful nested scopes. Only the outer transaction owns the commit.
pub trait SavepointSession: Session {
    fn savepoint<T, E, F>(&mut self, op: F) -> Result<T, SavepointError<E, Self::Error>>
    where
        F: FnOnce(&mut Self) -> Result<T, E>;
}

/// A driver that can validate outstanding constraints before test rollback.
/// The check runs only after the callback succeeds, on its original session.
pub trait SandboxSession: Session {
    /// Force deferred checks and reject an aborted transaction. This may
    /// change constraint timing for the remainder of the transaction.
    fn check_constraints(&mut self) -> Result<(), Self::Error>;
}

/// A sandbox never commits. Operation and check failures retain any
/// additional failure to confirm rollback.
#[derive(Debug, PartialEq, Eq)]
pub enum SandboxError<E, D> {
    Begin(D),
    Operation {
        error: E,
        rollback: Option<Box<D>>,
    },
    Check {
        error: D,
        rollback: Option<Box<D>>,
    },
    /// The callback and checks succeeded, but rollback was not confirmed.
    Rollback(D),
}

/// A successful result confirms both validation and rollback.
pub type SandboxResult<T, E, D> = Result<T, SandboxError<E, D>>;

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
    /// Explicit adapter capability; legacy adapters keep Binary rejection.
    fn supports_binary_transport(&self) -> bool {
        false
    }
    fn select_typed(
        &self,
        sql: &str,
        legacy: &[&[u8]],
        _typed: &[super::TransportValue],
        _formats: &[super::TransportKind],
        max: usize,
    ) -> Result<RawRows, Self::Error> {
        self.select(sql, legacy, max)
    }
    type Tx: Session<Error = Self::Error>;
    fn dialect(&self) -> Dialect;
    fn select(&self, sql: &str, params: &[&[u8]], max: usize) -> Result<RawRows, Self::Error>;
    fn begin(&self) -> Result<Self::Tx, Self::Error>;

    /// Insert one record in a new transaction. Use tx.insert to compose writes.
    fn insert<M: Model>(&self, change: Insert<M>) -> WriteResult<M, Self::Error>
    where
        Self::Tx: WriteSession,
    {
        self.transaction(|tx| tx.insert(change))
    }

    /// Find by unique key or insert with the remaining fields as defaults.
    fn find_or_create<M: Model>(
        &self,
        insert: Insert<M>,
        key: Conflict<M>,
    ) -> CreationResult<M, Self::Error>
    where
        Self::Tx: WriteSession,
    {
        let lookup = Lookup::new(insert, key)
            .map_err(|error| TransactionError::Operation(WriteError::Build(error)))?;
        self.transaction(|tx| lookup.resolve(tx, true))
    }

    /// Prefer an insert, then look up the winner of a targeted conflict.
    fn create_or_find<M: Model>(
        &self,
        insert: Insert<M>,
        key: Conflict<M>,
    ) -> CreationResult<M, Self::Error>
    where
        Self::Tx: WriteSession,
    {
        let lookup = Lookup::new(insert, key)
            .map_err(|error| TransactionError::Operation(WriteError::Build(error)))?;
        self.transaction(|tx| lookup.resolve(tx, false))
    }

    /// Update a single scoped record. No match returns None.
    fn update<M: Model>(&self, change: Update<M>) -> WriteResult<M, Self::Error>
    where
        Self::Tx: WriteSession,
    {
        self.transaction(|tx| tx.update(change))
    }

    /// Update and classify guarded misses in one transaction. See [WriteSession::update_checked].
    fn update_checked<M: Model>(&self, change: Update<M>) -> CheckedWriteResult<M, Self::Error>
    where
        Self::Tx: WriteSession,
    {
        self.transaction(|tx| tx.update_checked(change))
    }

    /// Delete and classify guarded misses in one transaction. See [WriteSession::delete_checked].
    fn delete_checked<M: Model>(&self, change: Delete<M>) -> CheckedWriteResult<M, Self::Error>
    where
        Self::Tx: WriteSession,
    {
        self.transaction(|tx| tx.delete_checked(change))
    }

    /// Delete one record in its own transaction and decode the removed row.
    fn delete<M: Model>(&self, change: Delete<M>) -> WriteResult<M, Self::Error>
    where
        Self::Tx: WriteSession,
    {
        self.transaction(|tx| tx.delete(change))
    }

    /// Insert a batch in one transaction. An empty input opens no connection.
    fn insert_all<M: Model>(&self, rows: Vec<Insert<M>>) -> BulkResult<Self::Error>
    where
        Self::Tx: BulkSession,
    {
        let statements = Insert::batch(rows)
            .map_err(|error| TransactionError::Operation(WriteError::Build(error)))?;
        if statements.is_empty() {
            return Ok(0);
        }
        self.transaction(|tx| run_batch(tx, statements))
    }

    /// Update every matching row and return the server's affected count.
    fn update_all<M: Model>(&self, change: Update<M>) -> BulkResult<Self::Error>
    where
        Self::Tx: BulkSession,
    {
        self.transaction(|tx| tx.update_all(change))
    }

    /// Delete every matching row and return the server's affected count.
    fn delete_all<M: Model>(&self, change: Delete<M>) -> BulkResult<Self::Error>
    where
        Self::Tx: BulkSession,
    {
        self.transaction(|tx| tx.delete_all(change))
    }

    /// Return all inserted or updated models. A limit violation aborts the entire batch.
    fn insert_all_returning<M: Model>(
        &self,
        rows: Vec<Insert<M>>,
        limit: PageLimit,
    ) -> ReturningResult<M, Self::Error>
    where
        Self::Tx: ReturningSession,
    {
        let statements = Insert::batch_returning(rows)
            .map_err(|error| TransactionError::Operation(WriteError::Build(error)))?;
        if statements.is_empty() {
            return Ok(Vec::new());
        }
        self.transaction(|tx| run_returning(tx, statements, limit))
    }

    /// Update all matches and decode their stored values before commit.
    fn update_all_returning<M: Model>(
        &self,
        change: Update<M>,
        limit: PageLimit,
    ) -> ReturningResult<M, Self::Error>
    where
        Self::Tx: ReturningSession,
    {
        self.transaction(|tx| tx.update_all_returning(change, limit))
    }

    /// Delete all matches and decode the removed rows before commit.
    fn delete_all_returning<M: Model>(
        &self,
        change: Delete<M>,
        limit: PageLimit,
    ) -> ReturningResult<M, Self::Error>
    where
        Self::Tx: ReturningSession,
    {
        self.transaction(|tx| tx.delete_all_returning(change, limit))
    }

    /// Validate the manifest against recorded history without applying DDL.
    fn migration_status(&self, changes: &[Migration]) -> MigrationResult<Self::Error>
    where
        Self::Tx: MigrationSession,
    {
        migration::run(self, changes, Target::Status)
    }

    /// Apply all pending migrations in one transaction, with no automatic retry.
    fn migrate(&self, changes: &[Migration]) -> MigrationResult<Self::Error>
    where
        Self::Tx: MigrationSession,
    {
        self.migrate_to(changes, changes.len())
    }

    /// Apply through an inclusive version. Refuse downgrades and unknown targets.
    fn migrate_to(&self, changes: &[Migration], target: usize) -> MigrationResult<Self::Error>
    where
        Self::Tx: MigrationSession,
    {
        migration::run(self, changes, Target::Version(target))
    }

    /// Apply up to `count` pending versions atomically, starting only if the
    /// verified history still ends at `from`. Use zero for an empty database.
    /// A different starting version returns `MigrationError::UnexpectedVersion`
    /// before any change is installed.
    fn migrate_steps(
        &self,
        changes: &[Migration],
        from: usize,
        count: std::num::NonZeroUsize,
    ) -> MigrationResult<Self::Error>
    where
        Self::Tx: MigrationSession,
    {
        migration::run(self, changes, Target::Steps { from, count })
    }

    /// Undo installed versions newer than the inclusive target, newest first.
    /// Only explicit reverse scripts can run. The entire batch is atomic.
    fn revert_to(&self, changes: &[Migration], target: usize) -> MigrationResult<Self::Error>
    where
        Self::Tx: migration::ReversibleMigrationSession,
    {
        migration::revert(self, changes, target)
    }

    read_methods!();

    /// Fetch at most one matching child and reject duplicate matches.
    fn child<P: Model, C: Model, K: ForeignKey>(
        &self,
        relationship: &HasOne<P, C, K>,
        parent: &P,
        mut query: Select<C>,
    ) -> Result<Option<C>, PreloadError<Self::Error>> {
        query.with_dialect(self.dialect());
        relationship.preload(parent, query, |sql, params, max| {
            self.select(sql, params, max)
        })
    }

    /// Load one optional child per parent in a single query.
    fn child_per_parent<P: Model, C: Model, K: ForeignKey>(
        &self,
        relationship: &HasOne<P, C, K>,
        parents: &[P],
        mut query: Select<C>,
    ) -> Result<Vec<Option<C>>, PreloadError<Self::Error>> {
        query.with_dialect(self.dialect());
        relationship.preload_many(parents, query, |sql, params, max| {
            self.select(sql, params, max)
        })
    }

    fn children<P: Model, C: Model, K: ForeignKey>(
        &self,
        relationship: &HasMany<P, C, K>,
        parent: &P,
        mut query: Select<C>,
    ) -> Result<Vec<C>, PreloadError<Self::Error>> {
        query.with_dialect(self.dialect());
        relationship.preload(parent, query, |sql, params, max| {
            self.select(sql, params, max)
        })
    }

    /// Load children using an already verified parent key, e.g. from pluck_one.
    /// The caller must check parent access. Each child key is still validated.
    fn children_by_key<P: Model, C: Model, K: ForeignKey>(
        &self,
        relationship: &HasMany<P, C, K>,
        key: K::Key,
        mut query: Select<C>,
    ) -> Result<Vec<C>, PreloadError<Self::Error>> {
        query.with_dialect(self.dialect());
        relationship.preload_key(key, query, |sql, params, max| self.select(sql, params, max))
    }

    /// Fetch one shared page of children grouped in input parent order.
    fn children_many<P: Model, C: Model, K>(
        &self,
        relationship: &impl BatchLoad<P, C, ChildGroups<C, K>>,
        parents: &[P],
        mut query: Select<C>,
    ) -> Result<ChildGroups<C, K>, PreloadError<Self::Error>> {
        query.with_dialect(self.dialect());
        relationship.load_batch(parents, query, |sql, params, max| {
            self.select(sql, params, max)
        })
    }

    fn parents<C: Model, P: Model, K>(
        &self,
        relationship: &impl BatchLoad<C, P, LoadedParents<P, K>>,
        children: &[C],
        mut query: Select<P>,
    ) -> Result<LoadedParents<P, K>, PreloadError<Self::Error>> {
        query.with_dialect(self.dialect());
        relationship.load_batch(children, query, |sql, params, max| {
            self.select(sql, params, max)
        })
    }

    /// Follow a typed join model in two bounded reads. Each is a separate SELECT.
    fn through<P: Model, J: Model, T: Model, A: AssociationKey, B: AssociationKey>(
        &self,
        relationship: &Through<P, J, T, A, B>,
        parents: &[P],
        mut links: Select<J>,
        mut targets: Select<T>,
    ) -> Result<LoadedThrough<T, A>, PreloadError<Self::Error>> {
        links.with_dialect(self.dialect());
        targets.with_dialect(self.dialect());
        relationship.preload_many(parents, links, targets, |sql, params, max| {
            self.select(sql, params, max)
        })
    }

    /// Describe the first named operation of a transaction. No connection is
    /// opened until the plan runs. All names must be unique static identifiers.
    fn plan<T, E, F>(&self, name: &'static str, op: F) -> TransactionPlan<'_, Self, plan::First<F>>
    where
        Self: Sized,
        F: FnOnce(&mut Self::Tx) -> Result<T, E>,
    {
        TransactionPlan::first(self, name, op)
    }

    /// Run once with synchronous, scoped after-commit and rollback callbacks.
    /// Inspect both fields of [TransactionReport] before handling any failure.
    fn transaction_with_callbacks<'env, T, E, C>(
        &self,
        op: impl FnOnce(&mut CallbackTransaction<'_, 'env, Self::Tx, C>) -> Result<T, E>,
    ) -> TransactionReport<T, E, Self::Error, C> {
        callbacks::run(self.begin(), op)
    }

    /// Run a test on one dedicated session. On success, check deferred
    /// constraints and return the value only after confirmed rollback.
    /// Use only the supplied session. Other connections, sequence advances
    /// and external effects are outside this scope. A panic drops the session.
    fn sandbox<T, E>(
        &self,
        op: impl FnOnce(&mut Self::Tx) -> Result<T, E>,
    ) -> SandboxResult<T, E, Self::Error>
    where
        Self::Tx: SandboxSession,
    {
        run_sandbox(self.begin(), op)
    }

    /// Commit on success, explicitly roll back a callback error, preserve both
    /// errors if rollback fails. A failed commit is never followed by a retry.
    fn transaction<T, E, F>(&self, op: F) -> Result<T, TransactionError<E, Self::Error>>
    where
        F: FnOnce(&mut Self::Tx) -> Result<T, E>,
    {
        run_transaction(self.begin(), op)
    }
}

/// Optional isolation support. Each driver defines the levels it can enforce.
/// Choose a level once when opening the outer transaction.
pub trait TransactionIsolation: Database {
    type Level;

    /// Start a dedicated transaction at the requested isolation level.
    fn begin_at(&self, level: Self::Level) -> Result<Self::Tx, Self::Error>;

    /// Like [Database::transaction_with_callbacks] at the requested isolation.
    fn transaction_with_callbacks_at<'env, T, E, C>(
        &self,
        level: Self::Level,
        op: impl FnOnce(&mut CallbackTransaction<'_, 'env, Self::Tx, C>) -> Result<T, E>,
    ) -> TransactionReport<T, E, Self::Error, C> {
        callbacks::run(self.begin_at(level), op)
    }

    /// Like [Database::sandbox] at a driver-supported isolation level.
    fn sandbox_at<T, E>(
        &self,
        level: Self::Level,
        op: impl FnOnce(&mut Self::Tx) -> Result<T, E>,
    ) -> SandboxResult<T, E, Self::Error>
    where
        Self::Tx: SandboxSession,
    {
        run_sandbox(self.begin_at(level), op)
    }

    /// Run once at the requested isolation level. The caller owns any retry.
    fn transaction_at<T, E, F>(
        &self,
        level: Self::Level,
        op: F,
    ) -> Result<T, TransactionError<E, Self::Error>>
    where
        F: FnOnce(&mut Self::Tx) -> Result<T, E>,
    {
        run_transaction(self.begin_at(level), op)
    }
}

fn run_sandbox<S: SandboxSession, T, E>(
    session: Result<S, S::Error>,
    op: impl FnOnce(&mut S) -> Result<T, E>,
) -> SandboxResult<T, E, S::Error> {
    let mut tx = session.map_err(SandboxError::Begin)?;
    let value = match op(&mut tx) {
        Ok(value) => value,
        Err(error) => {
            return Err(SandboxError::Operation {
                error,
                rollback: tx.rollback().err().map(Box::new),
            })
        }
    };
    if let Err(error) = tx.check_constraints() {
        return Err(SandboxError::Check {
            error,
            rollback: tx.rollback().err().map(Box::new),
        });
    }
    tx.rollback().map_err(SandboxError::Rollback)?;
    Ok(value)
}

fn run_transaction<S: Session, T, E, F>(
    session: Result<S, S::Error>,
    op: F,
) -> Result<T, TransactionError<E, S::Error>>
where
    F: FnOnce(&mut S) -> Result<T, E>,
{
    let mut tx = session.map_err(TransactionError::Begin)?;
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

#[cfg(test)]
mod tests {
    use super::super::migration::{Applied, MigrationError};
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
            if let "first" | "last" | "too-many" | "empty" = self.0 {
                assert_eq!(max, 1);
                assert_eq!(params, [b"1"]);
                if self.0 == "last" {
                    assert!(sql.ends_with(r#"ORDER BY "rank" DESC, "value" ASC LIMIT ?1"#));
                } else {
                    assert!(sql.ends_with(r#"ORDER BY "rank" ASC, "value" DESC LIMIT ?1"#));
                }
                let row = vec![Some(b"4".to_vec()), Some(b"8".to_vec())];
                return Ok(match self.0 {
                    "too-many" => vec![row; 2],
                    "empty" => vec![],
                    _ => vec![row],
                });
            }
            if self.0 == "summary" {
                assert_eq!(max, 1);
                assert_eq!(params, [b"4"]);
                assert_eq!(
                    sql,
                    r#"SELECT COUNT(*) FROM (SELECT 1 FROM "main"."counts" LIMIT ?1) AS page"#
                );
                return Ok(vec![vec![Some(b"3".to_vec())]]);
            }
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
        fn dialect(&self) -> Dialect {
            Database::dialect(self)
        }
        fn select(
            &mut self,
            sql: &str,
            params: &[&[u8]],
            max: usize,
        ) -> Result<RawRows, Self::Error> {
            Database::select(self, sql, params, max)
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

    impl LockingSession for Fake {
        type Lock = &'static str;
        fn lock<M: Model>(
            &mut self,
            query: Select<M>,
            mode: Self::Lock,
        ) -> Result<Vec<M>, FetchError<Self::Error>> {
            assert_eq!(mode, "exclusive");
            Session::all(self, query)
        }
    }

    impl WriteSession for Fake {
        fn execute_write(
            &mut self,
            _: &super::super::WriteStatement,
        ) -> Result<RawRows, Self::Error> {
            panic!("bulk writes must not request returned rows")
        }
    }

    impl BulkSession for Fake {
        fn execute_bulk(
            &mut self,
            statement: &super::super::BulkStatement,
        ) -> Result<u64, Self::Error> {
            match self.0 {
                "rollback" => Err("rejected"),
                "overflow" => Ok(u64::MAX),
                _ => Ok(statement.bindings().len() as u64),
            }
        }
    }

    #[test]
    fn bulk_insert_validates_before_begin_and_preserves_transaction_errors() {
        use super::super::{BuildError, Column};
        let change = || {
            let table = Table::<Count>::new("public", "counts", &["value"]).unwrap();
            Insert::new(table)
                .set(Column::new("value").unwrap(), &1i64)
                .unwrap()
        };
        assert_eq!(Fake("begin").insert_all::<Count>(vec![]), Ok(0));
        let mut rows: Vec<_> = (0..16).map(|_| change()).collect();
        rows.push(
            Insert::new(Table::new("other", "counts", &["value"]).unwrap())
                .set(Column::new("value").unwrap(), &1i64)
                .unwrap(),
        );
        assert_eq!(
            Fake("begin").insert_all(rows),
            Err(TransactionError::Operation(WriteError::Build(
                BuildError::InconsistentBatch { row: 16 }
            )))
        );
        assert_eq!(
            Fake("begin").insert_all(vec![change()]),
            Err(TransactionError::Begin("offline"))
        );
        assert_eq!(
            Fake("commit").insert_all(vec![change()]),
            Err(TransactionError::Commit("unknown"))
        );
        assert_eq!(
            Fake("rollback").insert_all(vec![change()]),
            Err(TransactionError::Rollback {
                operation: WriteError::Adapter("rejected"),
                rollback: "closed"
            })
        );
        assert_eq!(
            Fake("overflow").insert_all((0..17).map(|_| change()).collect()),
            Err(TransactionError::Operation(WriteError::CountOverflow))
        );
    }

    impl ReturningSession for Fake {
        fn execute_returning(
            &mut self,
            statement: &super::super::WriteStatement,
            remaining: usize,
        ) -> Result<RawRows, Self::Error> {
            assert!(statement.sql().ends_with(r#" RETURNING "value""#));
            let first = statement.bindings().len() == 16;
            assert_eq!(remaining, if first { 2 } else { 0 });
            if first {
                return Ok(vec![vec![Some(b"1".to_vec())], vec![Some(b"2".to_vec())]]);
            }
            match self.0 {
                "excess" => Ok(vec![vec![Some(b"3".to_vec())]]),
                "rollback" => Err("rejected"),
                _ => Ok(vec![]),
            }
        }
    }

    #[test]
    fn the_returning_budget_includes_all_statements_and_skips_empty_batches() {
        use super::super::{BuildError, Column};
        let change = |columns| {
            let table = Table::<Count>::new("public", "counts", columns).unwrap();
            Insert::new(table)
                .set(Column::new("value").unwrap(), &1i64)
                .unwrap()
        };
        let batch = || (0..17).map(|_| change(&["value"])).collect();
        let limit = PageLimit::new(2).unwrap();
        assert!(Fake("begin")
            .insert_all_returning::<Count>(vec![], limit)
            .unwrap()
            .is_empty());
        let mixed = vec![change(&["value"]), change(&["value", "other"])];
        assert_eq!(
            Fake("begin").insert_all_returning(mixed, limit).err(),
            Some(TransactionError::Operation(WriteError::Build(
                BuildError::InconsistentBatch { row: 1 }
            )))
        );
        let returned = Fake("").insert_all_returning(batch(), limit).unwrap();
        assert_eq!(returned.iter().map(|row| row.0).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(
            Fake("excess").insert_all_returning(batch(), limit).err(),
            Some(TransactionError::Operation(WriteError::TooManyRows))
        );
        assert_eq!(
            Fake("rollback").insert_all_returning(batch(), limit).err(),
            Some(TransactionError::Rollback {
                operation: WriteError::Adapter("rejected"),
                rollback: "closed"
            })
        );
        assert_eq!(
            Fake("commit").insert_all_returning(batch(), limit).err(),
            Some(TransactionError::Commit("unknown"))
        );
    }

    #[test]
    fn endpoint_reads_keep_order_priority_and_validate_the_row_cap() {
        use super::super::{Column, Order};
        struct Ranked(i64);
        impl Model for Ranked {
            fn from_row(fields: &[Option<Vec<u8>>]) -> Result<Self, RowError> {
                let row = Row::new(fields, 2)?;
                row.i64(1)?;
                Ok(Self(row.i64(0)?))
            }
        }
        let query = || {
            Select::<Ranked>::new(
                Table::new("main", "counts", &["value", "rank"]).unwrap(),
                PageLimit::new(4).unwrap(),
            )
        };
        let ordered = || {
            let mut select = query();
            select
                .order_by(&Column::<Ranked, i64>::new("rank").unwrap(), Order::Asc)
                .unwrap()
                .order_by(&Column::<Ranked, i64>::new("value").unwrap(), Order::Desc)
                .unwrap();
            select
        };
        assert_eq!(
            Fake("").lock_first(query(), "exclusive").err(),
            Some(FetchError::MissingOrder)
        );
        assert_eq!(
            Fake("first")
                .lock_first(ordered(), "exclusive")
                .unwrap()
                .unwrap()
                .0,
            4
        );
        assert!(Fake("empty")
            .lock_first(ordered(), "exclusive")
            .unwrap()
            .is_none());
        assert_eq!(
            Database::first(&Fake(""), query()).err(),
            Some(FetchError::MissingOrder)
        );
        assert_eq!(
            Session::last(&mut Fake(""), query()).err(),
            Some(FetchError::MissingOrder)
        );
        assert_eq!(
            Database::first(&Fake("first"), ordered())
                .unwrap()
                .unwrap()
                .0,
            4
        );
        assert_eq!(
            Session::last(&mut Fake("last"), ordered())
                .unwrap()
                .unwrap()
                .0,
            4
        );
        assert!(Database::first(&Fake("empty"), ordered())
            .unwrap()
            .is_none());
        assert_eq!(
            Session::first(&mut Fake("too-many"), ordered()).err(),
            Some(FetchError::TooManyRows {
                limit: 1,
                actual: 2
            })
        );
        let page = Select::<Count>::new(
            Table::new("main", "counts", &["value"]).unwrap(),
            PageLimit::new(4).unwrap(),
        );
        assert_eq!(Session::count(&mut Fake("summary"), page), Ok(3));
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

    impl TransactionIsolation for Fake {
        type Level = &'static str;
        fn begin_at(&self, level: Self::Level) -> Result<Fake, Self::Error> {
            assert_eq!(level, "snapshot");
            self.begin()
        }
    }

    #[test]
    fn isolation_uses_the_requested_level_and_never_replays_a_callback() {
        for (mode, result, expected) in [
            ("", Ok(7), Ok(7)),
            ("begin", Ok(7), Err(TransactionError::Begin("offline"))),
            ("commit", Ok(7), Err(TransactionError::Commit("unknown"))),
            ("", Err(9), Err(TransactionError::Operation(9))),
            (
                "rollback",
                Err(9),
                Err(TransactionError::Rollback {
                    operation: 9,
                    rollback: "closed",
                }),
            ),
        ] {
            let mut calls = 0;
            let outcome = Fake(mode).transaction_at("snapshot", |_| {
                calls += 1;
                result
            });
            assert_eq!(outcome, expected);
            assert_eq!(calls, if mode == "begin" { 0 } else { 1 });
        }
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

    // Simulate a backend with a one-record page so every history boundary
    // gets exercised independently of the PostgreSQL wire implementation.
    impl MigrationSession for Fake {
        fn lock_migrations(&mut self) -> Result<(), Self::Error> {
            if self.0 == "busy" {
                Err("busy")
            } else {
                Ok(())
            }
        }
        fn history_after(&mut self, version: usize) -> Result<Vec<Applied>, Self::Error> {
            if self.0 == "unavailable" {
                return Err("offline");
            }
            if version >= 2 {
                return Ok(Vec::new());
            }
            Ok(vec![Applied {
                version: if self.0 == "gap" {
                    version + 2
                } else {
                    version + 1
                },
                name: if version == 0 {
                    b"one".to_vec()
                } else {
                    b"two".to_vec()
                },
                sql: b"SELECT 1".to_vec(),
            }])
        }
        fn prepare_migrations(&mut self) -> Result<(), Self::Error> {
            if self.0 == "inspect" {
                Err("unexpected write")
            } else {
                Ok(())
            }
        }
        fn install(&mut self, change: &Migration) -> Result<(), Self::Error> {
            assert_eq!(change.version, 3);
            if self.0 == "rollback" {
                Err("statement")
            } else {
                Ok(())
            }
        }
    }

    impl migration::ReversibleMigrationSession for Fake {
        fn revert(&mut self, change: &Migration) -> Result<(), Self::Error> {
            assert_eq!(self.0, "reverse");
            assert_eq!(change.version, 2);
            assert_eq!(change.down_sql(), Some("SELECT 2"));
            Ok(())
        }
    }

    #[test]
    fn migration_reversal_preflights_the_whole_range_before_preparation() {
        let mut steps = changes();
        steps[1] = Migration::new(2, "two", "SELECT 1").with_down("SELECT 2");
        let db = Fake("inspect");
        assert_eq!(db.revert_to(&steps, 2), db.migration_status(&steps));
        assert_eq!(
            db.revert_to(&steps, 0),
            Err(TransactionError::Operation(MigrationError::Irreversible {
                version: 1
            }))
        );
        assert_eq!(
            db.revert_to(&steps, 3),
            Err(TransactionError::Operation(MigrationError::Forward {
                current: 2,
                target: 3
            }))
        );
        assert_eq!(
            Fake("gap").revert_to(&steps, 1),
            Err(TransactionError::Operation(MigrationError::Diverged {
                version: 1
            }))
        );
        let report = Fake("reverse").revert_to(&steps, 1).unwrap();
        assert!(report.applied().is_empty());
        assert_eq!(report.installed()[0].name, "one");
        assert_eq!(report.reverted(), &report.pending()[..1]);
        assert_eq!(report.reverted()[0].name, "two");
        assert_eq!(report.pending()[1].name, "three");
    }

    fn changes() -> [Migration; 3] {
        [
            Migration::new(1, "one", "SELECT 1"),
            Migration::new(2, "two", "SELECT 1"),
            Migration::new(3, "three", "SELECT 1"),
        ]
    }

    #[test]
    fn migration_steps_guard_history_before_preparing_a_batch() {
        use std::num::NonZeroUsize;
        let mut steps = Vec::from(changes());
        steps.push(Migration::new(4, "four", "SELECT 1"));
        let one = NonZeroUsize::new(1).unwrap();
        let report = Fake("").migrate_steps(&steps, 2, one).unwrap();
        assert_eq!(report.current(), 3);
        assert_eq!(report.applied(), &report.installed()[2..3]);
        assert_eq!(report.pending()[0].version, 4);
        for expected in [1, 3] {
            assert_eq!(
                Fake("inspect").migrate_steps(&steps, expected, one),
                Err(TransactionError::Operation(
                    MigrationError::UnexpectedVersion {
                        expected,
                        current: 2
                    }
                ))
            );
        }
        assert_eq!(
            Fake("gap").migrate_steps(&steps, 1, one),
            Err(TransactionError::Operation(MigrationError::Diverged {
                version: 1
            }))
        );
        // The limit can exceed the backlog without wrapping the target.
        let report = Fake("")
            .migrate_steps(&steps[..3], 2, NonZeroUsize::MAX)
            .unwrap();
        assert_eq!(report.current(), 3);
        let report = Fake("inspect").migrate_steps(&steps[..2], 2, one).unwrap();
        assert!(report.applied().is_empty() && report.pending().is_empty());
    }

    #[test]
    fn migration_status_and_targets_use_validated_history() {
        let changes = changes();
        let report = Fake("inspect").migration_status(&changes).unwrap();
        assert_eq!(report.current(), 2);
        assert_eq!(report.installed()[1].name, "two");
        assert_eq!(report.pending()[0].name, "three");
        assert!(report.applied().is_empty());
        assert_eq!(Fake("inspect").migrate_to(&changes, 2).unwrap(), report);
        assert_eq!(
            Fake("").migrate(&changes).unwrap().applied(),
            report.pending()
        );
        assert_eq!(
            Fake("").migrate_to(&changes, 1),
            Err(TransactionError::Operation(MigrationError::Backward {
                current: 2,
                target: 1
            }))
        );
        assert_eq!(
            Fake("begin").migrate_to(&changes, 4),
            Err(TransactionError::Operation(MigrationError::UnknownTarget {
                target: 4,
                latest: 3
            }))
        );
    }

    #[test]
    fn invalid_manifest_fails_before_connecting() {
        for wrong in [0, 1, 3] {
            let mut changes = changes();
            changes[1].version = wrong;
            assert_eq!(
                Fake("begin").migrate(&changes),
                Err(TransactionError::Operation(
                    MigrationError::InvalidVersion {
                        expected: 2,
                        found: wrong
                    }
                ))
            );
        }
        for bad in ["", "  ", "a\0b"] {
            let mut changes = changes();
            changes[0] = Migration::new(1, "one", bad);
            assert_eq!(
                Fake("begin").migrate(&changes),
                Err(TransactionError::Operation(MigrationError::InvalidSql {
                    version: 1
                }))
            );
            changes[0] = Migration::new(1, "one", "SELECT 1").with_down(bad);
            assert_eq!(
                Fake("begin").migrate(&changes),
                Err(TransactionError::Operation(
                    MigrationError::InvalidDownSql { version: 1 }
                ))
            );
            changes[0] = Migration::new(1, bad, "SELECT 1");
            assert_eq!(
                Fake("begin").migrate(&changes),
                Err(TransactionError::Operation(MigrationError::InvalidName {
                    version: 1
                }))
            );
        }
    }

    #[test]
    fn migration_refuses_changed_missing_and_gapped_history() {
        let mut changes = changes();
        assert_eq!(
            Fake("gap").migrate(&changes),
            Err(TransactionError::Operation(MigrationError::Diverged {
                version: 1
            }))
        );
        assert_eq!(
            Fake("").migrate(&changes[..1]),
            Err(TransactionError::Operation(MigrationError::Diverged {
                version: 2
            }))
        );
        changes[1].name = "renamed";
        assert_eq!(
            Fake("").migrate(&changes),
            Err(TransactionError::Operation(MigrationError::Diverged {
                version: 2
            }))
        );
        changes[1] = Migration::new(2, "two", "SELECT 2");
        assert_eq!(
            Fake("").migrate(&changes),
            Err(TransactionError::Operation(MigrationError::Diverged {
                version: 2
            }))
        );
    }

    #[test]
    fn migration_keeps_driver_errors_and_unknown_commits_distinct() {
        let changes = changes();
        assert_eq!(
            Fake("busy").migrate(&changes),
            Err(TransactionError::Operation(MigrationError::Lock("busy")))
        );
        assert_eq!(
            Fake("unavailable").migrate(&changes),
            Err(TransactionError::Operation(MigrationError::History(
                "offline"
            )))
        );
        assert_eq!(
            Fake("rollback").migrate(&changes),
            Err(TransactionError::Rollback {
                operation: MigrationError::Install {
                    version: 3,
                    source: "statement"
                },
                rollback: "closed"
            })
        );
        assert_eq!(
            Fake("commit").migrate(&changes),
            Err(TransactionError::Commit("unknown"))
        );
    }
}
