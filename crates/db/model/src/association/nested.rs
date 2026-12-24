//! Cast one collection against a trusted, preloaded ownership scope.
use super::super::database::{Database, TransactionError};
use super::super::select::MAX_COLUMNS;
use super::super::{
    AssociationKey, BindValue, BuildError, CastValue, Changeset, Column, ConstraintKind, Entity,
    FieldCode, FieldError, ForeignKey, Id, Insert, Model, PageLimit, Update, WithChildren,
    WriteError, WriteSession,
};
use super::{HasMany, MAX_CHILDREN};
mod link;
use link::{Link, Scoped};

/// A failed association cast. Child indexes always refer to submitted rows.
/// Snapshot indexes refer to the caller's preloaded collection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NestedError {
    Parent(FieldError),
    ParentMismatch,
    Child { index: usize, error: FieldError },
    TooMany { limit: u16 },
    InvalidSnapshot { index: usize },
}

/// A validated draft or all errors in parent and submitted child order.
pub type NestedCast<T> = Result<T, Vec<NestedError>>;

const REMOVE: &str = "_remove";

/// A validated child operation in its original submission position.
#[derive(Debug, PartialEq, Eq)]
pub enum ChildChange<B, I = Id> {
    Insert(B),
    Update(I, B),
    Delete(I),
    Unlink(I),
}

impl<B, I: Copy> ChildChange<B, I> {
    /// The child key is assigned by the database for new records.
    pub fn id(&self) -> Option<I> {
        match self {
            Self::Insert(_) => None,
            Self::Update(id, _) | Self::Delete(id) | Self::Unlink(id) => Some(*id),
        }
    }
}

/// One scalar association, a generated child key and a submission limit.
pub type Nested<P, C, K = Id, I = Id> = NestedScope<P, C, HasMany<P, C, K>, I>;
/// The cast result for a scalar relationship.
pub type NestedChangeset<P, C, A, B, K = Id, I = Id> = NestedDraft<P, C, A, B, HasMany<P, C, K>, I>;
/// A composite owner with two to eight fields and a generated child key.
pub type KeyedNested<P, C, K, I = Id> = NestedScope<P, C, Scoped<P, C, K>, I>;
/// A nested draft with owner field types K in declaration order.
pub type KeyedNestedChangeset<P, C, X, Y, K, I = Id> = NestedDraft<P, C, X, Y, Scoped<P, C, K>, I>;
/// A two-column owner and a generated child key.
pub type CompositeNested<P, C, A, B, I = Id> = KeyedNested<P, C, (A, B), I>;
/// Parent and child inputs X and Y scoped by the two owner fields A and B.
pub type CompositeNestedChangeset<P, C, X, Y, A, B, I = Id> =
    KeyedNestedChangeset<P, C, X, Y, (A, B), I>;

/// An association ready to [cast](NestedScope::cast) parent and child inputs.
pub struct NestedScope<P: Entity, C: Entity, L: Link<P, C>, I: AssociationKey> {
    relation: L,
    key: Column<C, I>,
    limit: PageLimit,
    delete: bool,
    unlink: bool,
    parent: std::marker::PhantomData<P>,
}

/// A fully cast parent and ordered child changes. An absent identity means insert.
#[must_use]
pub struct NestedDraft<P: Entity, C: Entity, A, B, L: Link<P, C>, I: AssociationKey> {
    scope: NestedScope<P, C, L, I>,
    owner: Option<L::Owner>,
    parent: A,
    children: Vec<ChildChange<B, I>>,
}

impl<P: Entity, C: Entity, K: ForeignKey> HasMany<P, C, K> {
    /// Use a generated identity unique within the parent. See [NestedScope::cast].
    pub fn nested<I: AssociationKey>(
        self,
        key: Column<C, I>,
        limit: PageLimit,
    ) -> Result<Nested<P, C, K, I>, BuildError> {
        if self.parent_column.nullable {
            return Err(BuildError::NullKey);
        }
        NestedScope::new(self, key, limit)
    }
}

impl<P: Entity, C: Entity, L: Link<P, C>, I: AssociationKey> NestedScope<P, C, L, I> {
    fn new(relation: L, key: Column<C, I>, limit: PageLimit) -> Result<Self, BuildError> {
        if [key.field, key.name, REMOVE]
            .iter()
            .any(|field| relation.reserved(field.as_bytes()))
            || [key.field, key.name].contains(&REMOVE)
        {
            return Err(BuildError::ProtectedColumn);
        }
        if key.nullable {
            return Err(BuildError::NullKey);
        }
        if !C::table()?.columns.contains(&key.name) {
            return Err(BuildError::UnknownColumn);
        }
        if key.reader.is_none() {
            return Err(BuildError::MissingReader);
        }
        Ok(Self {
            relation,
            key,
            limit,
            delete: false,
            unlink: false,
            parent: std::marker::PhantomData,
        })
    }
}

fn field_errors(mut errors: Vec<FieldError>) -> Vec<FieldError> {
    if errors.is_empty() {
        errors.push(FieldError {
            field: "form",
            code: FieldCode::InvalidValue,
        });
    }
    errors
}

impl<P: Entity, C: Entity, O: AssociationKey, I: AssociationKey>
    NestedScope<P, C, HasMany<P, C, Option<O>>, I>
{
    /// Accept a loaded child ID and `_remove=unlink` to clear the foreign key.
    /// This permission does not enable deletion.
    #[must_use]
    pub fn allow_unlink(mut self) -> Self {
        self.unlink = true;
        self
    }
}

impl<P: Entity, C: Entity, L: Link<P, C>, I: AssociationKey + CastValue> NestedScope<P, C, L, I> {
    /// Accept a loaded child ID and `_remove=delete` to delete that row.
    /// This permission does not enable unlinking.
    #[must_use]
    pub fn allow_delete(mut self) -> Self {
        self.delete = true;
        self
    }

    fn snapshot(
        &self,
        current: Option<&WithChildren<P, C>>,
    ) -> Result<(Option<L::Owner>, Vec<I>), NestedError> {
        let Some(snapshot) = current else {
            return Ok((None, Vec::new()));
        };
        let owner = self
            .relation
            .owner(&snapshot.record)
            .ok_or(NestedError::ParentMismatch)?;
        let mut allowed = Vec::new();
        for (index, row) in snapshot.children.iter().enumerate() {
            let id = self
                .key
                .original(row)
                .ok()
                .flatten()
                .copied()
                .ok_or(NestedError::InvalidSnapshot { index })?;
            if index >= MAX_CHILDREN
                || !self.relation.matches(row, owner, false)
                || allowed.contains(&id)
            {
                return Err(NestedError::InvalidSnapshot { index });
            }
            allowed.push(id);
        }
        Ok((Some(owner), allowed))
    }

    fn key_error(&self, code: FieldCode) -> FieldError {
        FieldError {
            field: self.key.field,
            code,
        }
    }

    fn existing_id(&self, raw: &[u8], allowed: &[I], seen: &mut Vec<I>) -> Result<I, FieldError> {
        let id = self.key.cast(raw)?;
        if seen.contains(&id) {
            return Err(self.key_error(FieldCode::Conflict));
        }
        seen.push(id);
        if !allowed.contains(&id) {
            return Err(self.key_error(FieldCode::InvalidId));
        }
        Ok(id)
    }

    fn removal<B>(
        &self,
        id: I,
        action: &[u8],
        pairs: usize,
    ) -> Result<ChildChange<B, I>, FieldError> {
        // Only the identity and action may be present. Repeated controls fail too.
        match (pairs, action) {
            (2, b"delete") if self.delete => Ok(ChildChange::Delete(id)),
            (2, b"unlink") if self.unlink && self.relation.can_unlink() => {
                Ok(ChildChange::Unlink(id))
            }
            _ => Err(FieldError {
                field: REMOVE,
                code: FieldCode::InvalidValue,
            }),
        }
    }

    fn reserved(&self, name: &[u8]) -> bool {
        self.relation.reserved(name) || name == self.key.name.as_bytes()
    }

    /// Pass None for a new parent. For edits, preload the rows the caller may edit.
    /// The child callback receives decoded pairs without the routing key.
    /// Use cast! to whitelist fields. Omitted records are left alone.
    /// Each row may contain at most 64 decoded pairs, including its ID.
    /// The reserved `_remove` field requires a separate opt-in per action.
    /// A removal accepts only the ID and action and skips the child callback.
    pub fn cast<A, B, R, N, V>(
        self,
        current: Option<&WithChildren<P, C>>,
        parent: Changeset<A>,
        rows: &[R],
        mut child: impl FnMut(&[(&[u8], &[u8])]) -> Changeset<B>,
    ) -> NestedCast<NestedDraft<P, C, A, B, L, I>>
    where
        R: AsRef<[(N, V)]>,
        N: AsRef<[u8]>,
        V: AsRef<[u8]>,
    {
        let mut errors = Vec::new();
        let parent = match parent {
            Ok(value) => Some(value),
            Err(fields) => {
                errors.extend(field_errors(fields).into_iter().map(NestedError::Parent));
                None
            }
        };
        if rows.len() > usize::from(self.limit.get()) {
            errors.push(NestedError::TooMany {
                limit: self.limit.get(),
            });
            return Err(errors);
        }
        let (owner, allowed) = match self.snapshot(current) {
            Ok(scope) => scope,
            Err(error) => {
                errors.push(error);
                return Err(errors);
            }
        };

        let mut seen = Vec::new();
        let mut children = Vec::new();
        for (index, row) in rows.iter().enumerate() {
            let at = |error| NestedError::Child { index, error };
            let pairs = row.as_ref();
            if pairs.len() > MAX_COLUMNS {
                errors.push(at(FieldError {
                    field: "form",
                    code: FieldCode::TooLong,
                }));
                continue;
            }
            let mut fields = Vec::with_capacity(pairs.len());
            let mut route = None;
            let mut removal = None;
            for (name, value) in pairs {
                let name = name.as_ref();
                if name == self.key.field.as_bytes() {
                    if route.is_some() {
                        errors.push(at(self.key_error(FieldCode::InvalidValue)));
                    } else {
                        route = Some(value.as_ref());
                    }
                } else if name == REMOVE.as_bytes() {
                    removal = Some(value.as_ref());
                } else if self.reserved(name) {
                    errors.push(at(FieldError {
                        field: "form",
                        code: FieldCode::InvalidValue,
                    }));
                } else {
                    fields.push((name, value.as_ref()));
                }
            }
            let id = route.and_then(|raw| match self.existing_id(raw, &allowed, &mut seen) {
                Ok(id) => Some(id),
                Err(error) => {
                    errors.push(at(error));
                    None
                }
            });
            if let Some(action) = removal {
                if route.is_none() {
                    errors.push(at(self.key_error(FieldCode::Required)));
                }
                if let Some(id) = id {
                    match self.removal(id, action, pairs.len()) {
                        Ok(change) => children.push(change),
                        Err(error) => errors.push(at(error)),
                    }
                }
                continue;
            }
            match child(&fields) {
                Ok(value) => children.push(match id {
                    Some(id) => ChildChange::Update(id, value),
                    None => ChildChange::Insert(value),
                }),
                Err(fields) => errors.extend(field_errors(fields).into_iter().map(at)),
            }
        }
        match parent {
            Some(parent) if errors.is_empty() => Ok(NestedDraft {
                scope: self,
                owner,
                parent,
                children,
            }),
            _ => Err(errors),
        }
    }
}

impl<P: Entity, C: Entity, A, B, L: Link<P, C>, I: AssociationKey> NestedDraft<P, C, A, B, L, I> {
    /// Number of submitted children, excluding omitted records.
    pub fn len(&self) -> usize {
        self.children.len()
    }
    /// True when no children were submitted. The parent still gets saved.
    pub fn is_empty(&self) -> bool {
        self.children.is_empty()
    }
    /// Validated input to the parent assignment callback.
    pub fn parent(&self) -> &A {
        &self.parent
    }
    /// Inspect every submitted operation in execution order, including removals.
    pub fn children(&self) -> &[ChildChange<B, I>] {
        &self.children
    }
}

/// A missing or unexpectedly relinked RETURNING row aborts the write.
#[derive(Debug, PartialEq, Eq)]
pub enum NestedWriteError<E> {
    Parent(WriteError<E>),
    ParentMismatch,
    Child { index: usize, error: WriteError<E> },
    ChildMismatch { index: usize },
}

pub type NestedResult<P, C, E> =
    Result<WithChildren<P, C>, TransactionError<NestedWriteError<E>, E>>;

enum Action<M: Model> {
    Insert(Insert<M>),
    Update(Update<M>),
}

/// Assign fields to an already scoped operation. Routing columns are protected.
#[must_use]
pub struct NestedWrite<M: Model>(Action<M>);

impl<M: Entity> NestedWrite<M> {
    fn new<I: AssociationKey, O: AssociationKey>(
        key: Column<M, I>,
        id: Option<I>,
        owner: Option<(Column<M, O>, O)>,
    ) -> Result<Self, BuildError> {
        let foreign = owner.map(|(column, _)| column.name);
        Ok(Self(match id {
            Some(id) => {
                let mut update = Update::new(M::table()?, key, &id)?;
                if let Some((column, value)) = owner {
                    update = update.filter(column, &value)?;
                }
                Action::Update(update.protect_keys(key.name, foreign))
            }
            None => {
                let mut insert = Insert::new(M::table()?);
                if let Some((column, value)) = owner {
                    insert = insert.set(column, &value)?;
                }
                Action::Insert(insert.protect_keys(key.name, foreign))
            }
        }))
    }

    /// True for a row without an existing identity.
    pub fn is_insert(&self) -> bool {
        matches!(self.0, Action::Insert(_))
    }

    pub fn set<T: BindValue>(self, column: Column<M, T>, value: &T) -> Result<Self, BuildError> {
        Ok(Self(match self.0 {
            Action::Insert(insert) => Action::Insert(insert.set(column, value)?),
            Action::Update(update) => Action::Update(update.set(column, value)?),
        }))
    }

    pub fn set_null<T>(self, column: Column<M, T>) -> Result<Self, BuildError> {
        Ok(Self(match self.0 {
            Action::Insert(insert) => Action::Insert(insert.set_null(column)?),
            Action::Update(update) => Action::Update(update.set_null(column)?),
        }))
    }

    /// Attach an immediate, named database constraint to an application field.
    pub fn constraint<T>(
        self,
        kind: ConstraintKind,
        column: Column<M, T>,
        name: &'static str,
    ) -> Result<Self, BuildError> {
        Ok(Self(match self.0 {
            Action::Insert(insert) => Action::Insert(insert.constraint(kind, column, name)?),
            Action::Update(update) => Action::Update(update.constraint(kind, column, name)?),
        }))
    }

    fn execute<S: WriteSession>(self, tx: &mut S) -> Result<Option<M>, WriteError<S::Error>> {
        match self.0 {
            Action::Insert(insert) => tx.insert(insert),
            Action::Update(update) => tx.update(update),
        }
    }
}

impl<P: Entity, C: Entity, A, B, L: Link<P, C>, I: AssociationKey> NestedDraft<P, C, A, B, L, I> {
    /// Commit the parent and submitted children together. The result contains
    /// inserted and updated children in input order. Never retries a failed commit.
    pub fn save<D: Database>(
        self,
        db: &D,
        parent: impl FnOnce(NestedWrite<P>, A) -> Result<NestedWrite<P>, BuildError>,
        child: impl FnMut(NestedWrite<C>, B) -> Result<NestedWrite<C>, BuildError>,
    ) -> NestedResult<P, C, D::Error>
    where
        D::Tx: WriteSession,
    {
        db.transaction(|tx| self.apply(tx, parent, child))
    }

    /// Compose within a caller-owned transaction. Propagate any error out of
    /// its callback so earlier writes roll back. Use save for automatic rollback.
    pub fn apply<S: WriteSession>(
        self,
        tx: &mut S,
        parent: impl FnOnce(NestedWrite<P>, A) -> Result<NestedWrite<P>, BuildError>,
        mut child: impl FnMut(NestedWrite<C>, B) -> Result<NestedWrite<C>, BuildError>,
    ) -> Result<WithChildren<P, C>, NestedWriteError<S::Error>> {
        let relation = self.scope.relation;
        let key = self.scope.key;
        let record = relation
            .parent_write(self.owner)
            .and_then(|write| parent(write, self.parent))
            .map_err(WriteError::Build)
            .and_then(|write| write.execute(tx))
            .map_err(NestedWriteError::Parent)?
            .ok_or(NestedWriteError::ParentMismatch)?;
        let owner = relation
            .owner(&record)
            .ok_or(NestedWriteError::ParentMismatch)?;
        if self.owner.is_some_and(|expected| expected != owner) {
            return Err(NestedWriteError::ParentMismatch);
        }

        let mut children = Vec::with_capacity(self.children.len());
        for (index, change) in self.children.into_iter().enumerate() {
            let id = change.id();
            let keep = matches!(change, ChildChange::Insert(_) | ChildChange::Update(_, _));
            let unlinked = matches!(change, ChildChange::Unlink(_));
            let row = match change {
                ChildChange::Delete(id) => relation
                    .delete(owner, key, &id)
                    .map_err(WriteError::Build)
                    .and_then(|delete| tx.delete(delete)),
                ChildChange::Unlink(id) => relation
                    .unlink(owner, key, &id)
                    .map_err(WriteError::Build)
                    .and_then(|update| tx.update(update)),
                ChildChange::Insert(value) | ChildChange::Update(_, value) => relation
                    .child_write(owner, key, id)
                    .and_then(|write| child(write, value))
                    .map_err(WriteError::Build)
                    .and_then(|write| write.execute(tx)),
            }
            .map_err(|error| NestedWriteError::Child { index, error })?
            .ok_or(NestedWriteError::ChildMismatch { index })?;
            let returned = key.original(&row).ok().flatten().copied();
            if !relation.matches(&row, owner, unlinked)
                || returned.is_none()
                || (id.is_some() && id != returned)
            {
                return Err(NestedWriteError::ChildMismatch { index });
            }
            if keep {
                children.push(row);
            }
        }
        Ok(WithChildren { record, children })
    }
}
