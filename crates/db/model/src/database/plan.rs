//! Typed, named steps on a single borrowed transaction.
use super::super::verified;
use super::{
    Database, SandboxError, SandboxResult, SandboxSession, TransactionError, TransactionIsolation,
};

type Name = &'static str;

/// Invalid plans fail before BEGIN. A failed step keeps the original error.
#[derive(Debug, PartialEq, Eq)]
pub enum PlanError<E> {
    /// Zero-based position of a name outside the identifier grammar.
    InvalidName {
        index: usize,
    },
    DuplicateName {
        name: &'static str,
    },
    Step {
        name: &'static str,
        error: E,
    },
}

/// Commit and rollback errors stay distinct from a failed step.
pub type PlanResult<T, E, D> = Result<T, TransactionError<PlanError<E>, D>>;

/// Build with [Database::plan]. Each step runs at most once, in order.
/// Use only the supplied session for work that must share the transaction.
#[must_use]
pub struct TransactionPlan<'db, D, A> {
    db: &'db D,
    steps: A,
}

// The sequence is constructed only by plan, then and tap. Store the original
// callbacks so captured references and intermediate values need no boxing.
pub struct First<F>(Name, F);
pub struct Then<A, F>(A, Name, F);
pub struct Tap<A, F>(A, Name, F);

/// A plan's typed sequence. Use this bound with an opaque return type
/// to compose a plan in one function and extend it in another.
/// The plan owns its sequence and controls transaction execution.
pub trait PlanSteps<S> {
    type Output;
    type Error;

    #[doc(hidden)]
    fn names(&self) -> Vec<Name>;
    #[doc(hidden)]
    fn execute(self, tx: &mut S) -> Result<Self::Output, PlanError<Self::Error>>;
}

impl<S, T, E, F: FnOnce(&mut S) -> Result<T, E>> PlanSteps<S> for First<F> {
    type Output = T;
    type Error = E;

    fn names(&self) -> Vec<Name> {
        vec![self.0]
    }

    fn execute(self, tx: &mut S) -> Result<T, PlanError<E>> {
        let First(name, op) = self;
        op(tx).map_err(|error| PlanError::Step { name, error })
    }
}

impl<S, A: PlanSteps<S>, F, T> PlanSteps<S> for Then<A, F>
where
    F: FnOnce(&mut S, A::Output) -> Result<T, A::Error>,
{
    type Output = T;
    type Error = A::Error;

    fn names(&self) -> Vec<Name> {
        let mut names = self.0.names();
        names.push(self.1);
        names
    }

    fn execute(self, tx: &mut S) -> Result<T, PlanError<A::Error>> {
        let Then(previous, name, op) = self;
        let value = previous.execute(tx)?;
        op(tx, value).map_err(|error| PlanError::Step { name, error })
    }
}

impl<S, A: PlanSteps<S>, F> PlanSteps<S> for Tap<A, F>
where
    F: FnOnce(&mut S, &A::Output) -> Result<(), A::Error>,
{
    type Output = A::Output;
    type Error = A::Error;

    fn names(&self) -> Vec<Name> {
        let mut names = self.0.names();
        names.push(self.1);
        names
    }

    fn execute(self, tx: &mut S) -> Result<A::Output, PlanError<A::Error>> {
        let Tap(previous, name, op) = self;
        let value = previous.execute(tx)?;
        op(tx, &value).map_err(|error| PlanError::Step { name, error })?;
        Ok(value)
    }
}

impl<'db, D, F> TransactionPlan<'db, D, First<F>> {
    pub(super) fn first(db: &'db D, name: Name, op: F) -> Self {
        Self {
            db,
            steps: First(name, op),
        }
    }
}

impl<'db, D: Database, A: PlanSteps<D::Tx>> TransactionPlan<'db, D, A> {
    /// Consume the previous result and return the next typed value.
    pub fn then<T, F>(self, name: Name, op: F) -> TransactionPlan<'db, D, Then<A, F>>
    where
        F: FnOnce(&mut D::Tx, A::Output) -> Result<T, A::Error>,
    {
        TransactionPlan {
            db: self.db,
            steps: Then(self.steps, name, op),
        }
    }

    /// Borrow the previous result for a fallible step and keep it on success.
    /// This runs inside the transaction, before commit.
    pub fn tap<F>(self, name: Name, op: F) -> TransactionPlan<'db, D, Tap<A, F>>
    where
        F: FnOnce(&mut D::Tx, &A::Output) -> Result<(), A::Error>,
    {
        TransactionPlan {
            db: self.db,
            steps: Tap(self.steps, name, op),
        }
    }

    /// Inspect the execution order without opening a connection or running code.
    pub fn names(&self) -> Vec<Name> {
        self.steps.names()
    }

    /// Check every name without starting a transaction or invoking any callback.
    pub fn validate(&self) -> Result<(), PlanError<A::Error>> {
        let names = self.names();
        for (index, &name) in names.iter().enumerate() {
            if !verified::valid_identifier(name.as_bytes()) {
                return Err(PlanError::InvalidName { index });
            }
            if names[..index].contains(&name) {
                return Err(PlanError::DuplicateName { name });
            }
        }
        Ok(())
    }

    /// Validate names before opening a [Database::sandbox]. Return the final
    /// value after rollback, retaining step names on operation failure.
    pub fn sandbox(self) -> SandboxResult<A::Output, PlanError<A::Error>, D::Error>
    where
        D::Tx: SandboxSession,
    {
        self.validate().map_err(|error| SandboxError::Operation {
            error,
            rollback: None,
        })?;
        self.db.sandbox(|tx| self.steps.execute(tx))
    }

    /// Validate the plan and run it once. Only the final value crosses commit.
    pub fn run(self) -> PlanResult<A::Output, A::Error, D::Error> {
        self.validate().map_err(TransactionError::Operation)?;
        self.db.transaction(|tx| self.steps.execute(tx))
    }

    /// Run once at a driver-supported isolation level.
    pub fn run_at(self, level: D::Level) -> PlanResult<A::Output, A::Error, D::Error>
    where
        D: TransactionIsolation,
    {
        self.validate().map_err(TransactionError::Operation)?;
        self.db.transaction_at(level, |tx| self.steps.execute(tx))
    }
}
