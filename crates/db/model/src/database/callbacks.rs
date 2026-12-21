//! Synchronous transaction-scoped callbacks. No user code runs on drop.
use super::{run_transaction, SavepointError, SavepointSession, Session, TransactionError};
use std::ops::{Deref, DerefMut};

/// A returned callback error never changes the outcome of a database operation.
#[derive(Debug, PartialEq, Eq)]
pub enum CallbackError<C> {
    AfterCommit(C),
    AfterRollback(C),
}

/// Inspect both fields. A committed value stays successful even if a callback
/// fails. A recovered savepoint can contribute errors to a successful report.
#[must_use]
#[derive(Debug, PartialEq, Eq)]
pub struct TransactionReport<T, E, D, C> {
    pub result: Result<T, TransactionError<E, D>>,
    pub callback_errors: Vec<CallbackError<C>>,
}

type Callback<'env, C> = Box<dyn FnOnce() -> Result<(), C> + 'env>;

struct Pending<'env, C> {
    commit: Vec<Callback<'env, C>>,
    rollback: Vec<Callback<'env, C>>,
}

impl<C> Pending<'_, C> {
    fn new() -> Self {
        Self {
            commit: Vec::new(),
            rollback: Vec::new(),
        }
    }
}

fn dispatch<C>(
    callbacks: Vec<Callback<'_, C>>,
    phase: impl Fn(C) -> CallbackError<C>,
    errors: &mut Vec<CallbackError<C>>,
) {
    for callback in callbacks {
        if let Err(error) = callback() {
            errors.push(phase(error));
        }
    }
}

/// A borrowed transaction with callbacks scoped to the current savepoint.
/// Session methods are available directly. Use this handle's own savepoint
/// method for nested callbacks. A callback can borrow from outside the
/// transaction but cannot retain the open session.
pub struct CallbackTransaction<'tx, 'env, S, C> {
    session: &'tx mut S,
    pending: &'tx mut Pending<'env, C>,
    errors: &'tx mut Vec<CallbackError<C>>,
}

impl<S, C> Deref for CallbackTransaction<'_, '_, S, C> {
    type Target = S;
    fn deref(&self) -> &S {
        self.session
    }
}

impl<S, C> DerefMut for CallbackTransaction<'_, '_, S, C> {
    fn deref_mut(&mut self) -> &mut S {
        self.session
    }
}

impl<'env, S, C: 'env> CallbackTransaction<'_, 'env, S, C> {
    /// Run once after the outer commit is confirmed. Returned errors are
    /// collected in execution order. A panic stops dispatch and aborts the process on Rattle.
    pub fn after_commit<F: FnOnce() -> Result<(), C> + 'env>(&mut self, callback: F) {
        self.pending.commit.push(Box::new(callback));
    }

    /// Run once after a confirmed rollback of this scope or an ancestor.
    /// A savepoint rollback can run this while its parent is still open.
    pub fn after_rollback<F: FnOnce() -> Result<(), C> + 'env>(&mut self, callback: F) {
        self.pending.rollback.push(Box::new(callback));
    }
}

impl<'env, S: SavepointSession, C> CallbackTransaction<'_, 'env, S, C> {
    /// Release transfers ownership to the parent. Only a successfully
    /// recovered operation error runs rollback callbacks immediately.
    pub fn savepoint<T, E>(
        &mut self,
        op: impl FnOnce(&mut CallbackTransaction<'_, 'env, S, C>) -> Result<T, E>,
    ) -> Result<T, SavepointError<E, S::Error>> {
        let mut child = Pending::new();
        let result = self.session.savepoint(|session| {
            op(&mut CallbackTransaction {
                session,
                pending: &mut child,
                errors: self.errors,
            })
        });
        match &result {
            Ok(_) => {
                self.pending.commit.extend(child.commit);
                self.pending.rollback.extend(child.rollback);
            }
            Err(SavepointError::Operation(_)) => {
                dispatch(child.rollback, CallbackError::AfterRollback, self.errors);
            }
            // Cleanup was incomplete. The parent must roll back. Keep
            // cleanup pending until a rollback is actually confirmed.
            Err(_) => self.pending.rollback.extend(child.rollback),
        }
        result
    }
}

pub(super) fn run<'env, S: Session, T, E, C>(
    session: Result<S, S::Error>,
    op: impl FnOnce(&mut CallbackTransaction<'_, 'env, S, C>) -> Result<T, E>,
) -> TransactionReport<T, E, S::Error, C> {
    let mut pending = Pending::new();
    let mut callback_errors = Vec::new();
    let result = run_transaction(session, |session| {
        op(&mut CallbackTransaction {
            session,
            pending: &mut pending,
            errors: &mut callback_errors,
        })
    });
    match &result {
        Ok(_) => dispatch(
            pending.commit,
            CallbackError::AfterCommit,
            &mut callback_errors,
        ),
        Err(TransactionError::Operation(_)) => dispatch(
            pending.rollback,
            CallbackError::AfterRollback,
            &mut callback_errors,
        ),
        Err(TransactionError::Commit(error)) if S::commit_rejected(error) => {
            dispatch(
                pending.rollback,
                CallbackError::AfterRollback,
                &mut callback_errors,
            );
        }
        _ => {}
    }
    TransactionReport {
        result,
        callback_errors,
    }
}
