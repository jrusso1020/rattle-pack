//! Operations that depend on the shape of the owner key.
//! The cast, transaction and child identity rules are shared.
use super::super::super::{CompositeHasMany, Delete};
use super::*;

pub trait Link<P: Entity, C: Entity> {
    type Owner: Copy + Eq;
    fn owner(&self, record: &P) -> Option<Self::Owner>;
    fn matches(&self, record: &C, owner: Self::Owner, unlinked: bool) -> bool;
    fn can_unlink(&self) -> bool;
    fn reserved(&self, name: &[u8]) -> bool;
    fn parent_write(&self, owner: Option<Self::Owner>) -> Result<NestedWrite<P>, BuildError>;
    fn child_write<I: AssociationKey>(
        &self,
        owner: Self::Owner,
        key: Column<C, I>,
        id: Option<I>,
    ) -> Result<NestedWrite<C>, BuildError>;
    fn delete<I: AssociationKey>(
        &self,
        owner: Self::Owner,
        key: Column<C, I>,
        id: &I,
    ) -> Result<Delete<C>, BuildError>;
    fn unlink<I: AssociationKey>(
        &self,
        owner: Self::Owner,
        key: Column<C, I>,
        id: &I,
    ) -> Result<Update<C>, BuildError>;
}

fn reserved<C: Model, T>(column: Column<C, T>, name: &[u8]) -> bool {
    name == column.field.as_bytes() || name == column.name.as_bytes()
}

impl<P: Entity, C: Entity, K: ForeignKey> Link<P, C> for HasMany<P, C, K> {
    type Owner = K::Key;
    fn owner(&self, record: &P) -> Option<K::Key> {
        Some((self.parent_key)(record))
    }
    fn matches(&self, row: &C, owner: K::Key, unlinked: bool) -> bool {
        let link: Option<K::Key> = (self.child_key)(row).into();
        link == if unlinked { None } else { Some(owner) }
    }
    fn can_unlink(&self) -> bool {
        self.foreign_column.nullable
    }
    fn reserved(&self, name: &[u8]) -> bool {
        reserved(self.foreign_column, name)
    }
    fn parent_write(&self, owner: Option<K::Key>) -> Result<NestedWrite<P>, BuildError> {
        NestedWrite::new::<K::Key, K::Key>(self.parent_column, owner, None)
    }
    fn child_write<I: AssociationKey>(
        &self,
        owner: K::Key,
        key: Column<C, I>,
        id: Option<I>,
    ) -> Result<NestedWrite<C>, BuildError> {
        NestedWrite::new(key, id, Some((self.foreign_column, owner)))
    }
    fn delete<I: AssociationKey>(
        &self,
        owner: K::Key,
        key: Column<C, I>,
        id: &I,
    ) -> Result<Delete<C>, BuildError> {
        self.delete_by_key(owner, key, id)
    }
    fn unlink<I: AssociationKey>(
        &self,
        owner: K::Key,
        key: Column<C, I>,
        id: &I,
    ) -> Result<Update<C>, BuildError> {
        Update::new(C::table()?, key, id)?
            .filter(self.foreign_column, &owner)?
            .set_null(self.foreign_column)
    }
}

/// A trusted pair scopes new and preloaded parents alike.
pub struct Pair<P: Entity, C: Entity, A: AssociationKey, B: ForeignKey> {
    relation: CompositeHasMany<P, C, A, B>,
    expected: (A, B::Key),
}

impl<P: Entity, C: Entity, A: AssociationKey, B: ForeignKey> CompositeHasMany<P, C, A, B> {
    /// Pass a trusted parent identity for creation or an edit. The child key is
    /// assigned by the database and must be unique within the parent.
    pub fn nested<I: AssociationKey>(
        self,
        expected: (A, B::Key),
        key: Column<C, I>,
        limit: PageLimit,
    ) -> Result<CompositeNested<P, C, A, B, I>, BuildError> {
        NestedScope::new(
            Pair {
                relation: self,
                expected,
            },
            key,
            limit,
        )
    }
}

impl<P: Entity, C: Entity, A: AssociationKey, B: AssociationKey, I: AssociationKey>
    NestedScope<P, C, Pair<P, C, A, Option<B>>, I>
{
    /// Clear the nullable part of a loaded child's link. A required tenant stays intact.
    #[must_use]
    pub fn allow_unlink(mut self) -> Self {
        self.unlink = true;
        self
    }
}

impl<P: Entity, C: Entity, A: AssociationKey, B: ForeignKey> Link<P, C> for Pair<P, C, A, B> {
    type Owner = (A, B::Key);
    fn owner(&self, record: &P) -> Option<Self::Owner> {
        self.relation
            .owner
            .value(record)
            .ok()
            .filter(|key| *key == self.expected)
    }
    fn matches(&self, row: &C, owner: Self::Owner, unlinked: bool) -> bool {
        if !unlinked {
            return self.relation.link(row) == Ok(Some(owner));
        }
        let (first, second) = self.relation.foreign.columns();
        let expected = if first.nullable { None } else { Some(&owner.0) };
        first.original(row) == Ok(expected) && second.original(row) == Ok(None)
    }
    fn can_unlink(&self) -> bool {
        self.relation.foreign.columns().1.nullable
    }
    fn reserved(&self, name: &[u8]) -> bool {
        let (first, second) = self.relation.foreign.columns();
        reserved(first, name) || reserved(second, name)
    }
    fn parent_write(&self, owner: Option<Self::Owner>) -> Result<NestedWrite<P>, BuildError> {
        let key = &self.relation.owner;
        let (first, second) = key.columns();
        Ok(NestedWrite(match owner {
            Some(id) => Action::Update(key.update(id)?),
            None => Action::Insert(
                Insert::new(P::table()?)
                    .set(first, &self.expected.0)?
                    .set(second, &self.expected.1)?
                    .protect_keys(first.name, Some(second.name)),
            ),
        }))
    }
    fn child_write<I: AssociationKey>(
        &self,
        owner: Self::Owner,
        key: Column<C, I>,
        id: Option<I>,
    ) -> Result<NestedWrite<C>, BuildError> {
        let (first, second) = self.relation.foreign.columns();
        Ok(NestedWrite(match id {
            Some(id) => Action::Update(
                self.relation
                    .update_by_key(owner, key, &id)?
                    .protect_child(key.name),
            ),
            None => Action::Insert(
                Insert::new(C::table()?)
                    .set(first, &owner.0)?
                    .set(second, &owner.1)?
                    .protect_keys(first.name, Some(second.name))
                    .protect_child(key.name),
            ),
        }))
    }
    fn delete<I: AssociationKey>(
        &self,
        owner: Self::Owner,
        key: Column<C, I>,
        id: &I,
    ) -> Result<Delete<C>, BuildError> {
        self.relation.delete_by_key(owner, key, id)
    }
    fn unlink<I: AssociationKey>(
        &self,
        owner: Self::Owner,
        key: Column<C, I>,
        id: &I,
    ) -> Result<Update<C>, BuildError> {
        let (first, second) = self.relation.foreign.columns();
        let update = Update::new(C::table()?, key, id)?
            .filter(first, &owner.0)?
            .filter(second, &owner.1)?
            .set_null(second)?;
        if first.nullable {
            update.set_null(first)
        } else {
            Ok(update)
        }
    }
}
