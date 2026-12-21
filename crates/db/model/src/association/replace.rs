//! Complete-set writes for a real join model with a unique pair of foreign keys.
use super::super::database::{Database, LockingSession, TransactionError};
use super::super::{Order, WriteError, WriteSession};
use super::{
    AssociationKey, BuildError, Entity, FetchError, Id, Model, PageLimit, Select, Through,
    MAX_CHILDREN,
};

/// A transaction that can serialize replacements on the owner row.
pub trait LinkSession: LockingSession + WriteSession {
    /// Return a blocking exclusive lock only if subsequent statements see the
    /// previous holder's committed writes. Return None for a stale snapshot.
    fn replacement_lock(&mut self) -> Result<Option<Self::Lock>, Self::Error>;
}

/// Target IDs in ascending order within each group.
#[derive(Debug, PartialEq, Eq)]
pub struct LinkChanges<B = Id> {
    pub added: Vec<B>,
    pub removed: Vec<B>,
    pub retained: Vec<B>,
}

/// Failures during a complete-set write. Propagate these out of the transaction.
#[derive(Debug, PartialEq, Eq)]
pub enum ReplaceError<E> {
    Build(BuildError),
    DuplicateTarget,
    Isolation,
    Adapter(E),
    Fetch(FetchError<E>),
    /// The owner must exist exactly once, even for an empty set.
    Owner,
    /// A locked page was out of scope or failed to advance by unique key.
    InvalidLinks,
    Write(WriteError<E>),
    /// A write did not return the expected pair of keys.
    UnexpectedWrite,
}

impl<E> From<BuildError> for ReplaceError<E> {
    fn from(error: BuildError) -> Self {
        Self::Build(error)
    }
}

/// An atomic replacement distinguishes operation, rollback and commit failures.
pub type ReplaceResult<E, B = Id> = Result<LinkChanges<B>, TransactionError<ReplaceError<E>, E>>;

impl<P: Entity, J: Entity, T: Model, A: AssociationKey, B: AssociationKey> Through<P, J, T, A, B> {
    /// Replace this owner's entire set. Only keys are read from the supplied
    /// records. New links use database defaults. Retained links are untouched.
    pub fn replace<D: Database>(
        &self,
        db: &D,
        owner: &P,
        targets: &[T],
    ) -> ReplaceResult<D::Error, B>
    where
        D::Tx: LinkSession,
        <D::Tx as LockingSession>::Lock: Copy,
    {
        let keys: Vec<_> = targets.iter().map(self.targets.parent_key).collect();
        self.replace_by_keys(db, (self.links.parent_key)(owner), &keys)
    }

    /// Atomically replace by ID. Empty clears this owner's links. Repeated
    /// IDs are rejected. Authorize the owner and all targets before calling.
    pub fn replace_by_keys<D: Database>(
        &self,
        db: &D,
        owner: A,
        targets: &[B],
    ) -> ReplaceResult<D::Error, B>
    where
        D::Tx: LinkSession,
        <D::Tx as LockingSession>::Lock: Copy,
    {
        db.transaction(|tx| self.replace_in(tx, owner, targets))
    }

    /// Replace by ID inside an existing transaction. Propagate errors to roll
    /// back earlier writes. Requires full visibility of this owner's links,
    /// immediate foreign keys and a unique, non-null pair of endpoint keys.
    /// Concurrent replacements must use the same owner and traversal direction.
    pub fn replace_in<S: LinkSession>(
        &self,
        tx: &mut S,
        owner: A,
        targets: &[B],
    ) -> Result<LinkChanges<B>, ReplaceError<S::Error>>
    where
        S::Lock: Copy,
    {
        let _ = self.link_key()?;
        let mut desired = targets.to_vec();
        desired.sort_unstable();
        if desired.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(ReplaceError::DuplicateTarget);
        }
        let lock = tx
            .replacement_lock()
            .map_err(ReplaceError::Adapter)?
            .ok_or(ReplaceError::Isolation)?;
        // There may be no links to lock. Read membership in a separate
        // statement after acquiring the common owner's row lock.
        let mut parent = Select::new(P::table()?, PageLimit::new(2).unwrap());
        parent.eq(&self.links.parent_column, &owner)?;
        let rows = tx.lock(parent, lock).map_err(ReplaceError::Fetch)?;
        if rows.len() != 1 || (self.links.parent_key)(&rows[0]) != owner {
            return Err(ReplaceError::Owner);
        }
        let current = self.lock_links(tx, owner, lock)?;
        let (retained, added): (Vec<_>, Vec<_>) = desired
            .iter()
            .copied()
            .partition(|key| current.binary_search(key).is_ok());
        let removed: Vec<_> = current
            .into_iter()
            .filter(|key| desired.binary_search(key).is_err())
            .collect();
        for &target in &removed {
            let row = tx
                .delete(self.detach_by_keys(owner, target)?)
                .map_err(ReplaceError::Write)?;
            self.check_pair(row, owner, target)?;
        }
        for &target in &added {
            let row = tx
                .insert(self.attach_by_keys(owner, target)?)
                .map_err(ReplaceError::Write)?;
            self.check_pair(row, owner, target)?;
        }
        Ok(LinkChanges {
            added,
            removed,
            retained,
        })
    }

    fn check_pair<E>(&self, row: Option<J>, owner: A, target: B) -> Result<(), ReplaceError<E>> {
        match row {
            Some(link)
                if (self.links.child_key)(&link) == owner
                    && (self.targets.child_key)(&link) == target =>
            {
                Ok(())
            }
            _ => Err(ReplaceError::UnexpectedWrite),
        }
    }

    fn lock_links<S: LinkSession>(
        &self,
        tx: &mut S,
        owner: A,
        lock: S::Lock,
    ) -> Result<Vec<B>, ReplaceError<S::Error>>
    where
        S::Lock: Copy,
    {
        let mut current = Vec::new();
        let target = &self.targets.foreign_column;
        let page = PageLimit::new(MAX_CHILDREN as u16).unwrap();
        loop {
            let mut query = Select::new(J::table()?, page);
            query
                .eq(&self.links.foreign_column, &owner)?
                .order_by(target, Order::Asc)?;
            if let Some(after) = current.last() {
                query.gt(target, after)?;
            }
            let links = tx.lock(query, lock).map_err(ReplaceError::Fetch)?;
            for link in &links {
                let key = (self.targets.child_key)(link);
                if (self.links.child_key)(link) != owner
                    || current.last().is_some_and(|last| *last >= key)
                {
                    return Err(ReplaceError::InvalidLinks);
                }
                current.push(key);
            }
            if links.len() < MAX_CHILDREN {
                return Ok(current);
            }
        }
    }
}
