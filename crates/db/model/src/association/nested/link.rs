//! Operations that depend on the shape of the owner key.
//! The cast, transaction and child identity rules are shared.
use super::super::super::{
    key::{association_widths, TupleKey},
    Delete, KeyedHasMany,
};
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

/// A trusted identity scopes both new and preloaded parents.
pub struct Scoped<P: Entity, C: Entity, K: TupleKey<P, C>> {
    relation: KeyedHasMany<P, C, K>,
    expected: K::Value,
}

impl<P: Entity, C: Entity, K: TupleKey<P, C>> KeyedHasMany<P, C, K>
where
    Scoped<P, C, K>: Link<P, C, Owner = K::Value>,
{
    /// Supply the authorized parent identity for creation or an edit.
    /// The database assigns child IDs unique within the parent.
    pub fn nested<I: AssociationKey>(
        self,
        expected: K::Value,
        key: Column<C, I>,
        limit: PageLimit,
    ) -> Result<KeyedNested<P, C, K, I>, BuildError> {
        NestedScope::new(
            Scoped {
                relation: self,
                expected,
            },
            key,
            limit,
        )
    }
}

// A successful unlink preserves every required field, including tenant IDs.
fn detached<C: Model, T: AssociationKey>(column: Column<C, T>, row: &C, value: &T) -> bool {
    let expected = if column.nullable { None } else { Some(value) };
    column.original(row) == Ok(expected)
}

macro_rules! nested_key {
    ($($t:ident $i:tt),+; $last:tt) => {
        impl<P: Entity, C: Entity, $($t: AssociationKey,)+ F: AssociationKey, I: AssociationKey>
            NestedScope<P, C, Scoped<P, C, ($($t,)+ Option<F>)>, I>
        {
            /// Clear the nullable suffix of a loaded child's link.
            #[must_use]
            pub fn allow_unlink(mut self) -> Self {
                self.unlink = true;
                self
            }
        }

        impl<P: Entity, C: Entity, $($t: AssociationKey,)+ F: ForeignKey>
            Link<P, C> for Scoped<P, C, ($($t,)+ F)>
        {
            type Owner = ($($t,)+ F::Key);

            fn owner(&self, record: &P) -> Option<Self::Owner> {
                self.relation.owner_key().value(record).ok().filter(|key| *key == self.expected)
            }
            fn matches(&self, row: &C, owner: Self::Owner, unlinked: bool) -> bool {
                if !unlinked {
                    return self.relation.link(row) == Ok(Some(owner));
                }
                let fields = self.relation.foreign.columns();
                $(detached(fields.$i, row, &owner.$i) &&)+ detached(fields.$last, row, &owner.$last)
            }
            fn can_unlink(&self) -> bool {
                self.relation.foreign.columns().$last.nullable
            }
            fn reserved(&self, name: &[u8]) -> bool {
                let fields = self.relation.foreign.columns();
                $(reserved(fields.$i, name) ||)+ reserved(fields.$last, name)
            }
            fn parent_write(&self, owner: Option<Self::Owner>) -> Result<NestedWrite<P>, BuildError> {
                let key = self.relation.owner_key();
                Ok(NestedWrite(match owner {
                    Some(id) => Action::Update(key.update(id)?),
                    None => Action::Insert(key.insert(self.expected)?),
                }))
            }
            fn child_write<I: AssociationKey>(
                &self, owner: Self::Owner, key: Column<C, I>, id: Option<I>,
            ) -> Result<NestedWrite<C>, BuildError> {
                Ok(NestedWrite(match id {
                    Some(id) => Action::Update(self.relation.update_by_key(owner, key, &id)?),
                    None => Action::Insert(self.relation.foreign_key().insert(owner)?.protect_child(key.name)),
                }))
            }
            fn delete<I: AssociationKey>(
                &self, owner: Self::Owner, key: Column<C, I>, id: &I,
            ) -> Result<Delete<C>, BuildError> {
                self.relation.delete_by_key(owner, key, id)
            }
            fn unlink<I: AssociationKey>(
                &self, owner: Self::Owner, key: Column<C, I>, id: &I,
            ) -> Result<Update<C>, BuildError> {
                let fields = self.relation.foreign.columns();
                let mut update = Update::new(C::table()?, key, id)?
                    $(.filter(fields.$i, &owner.$i)?)+
                    .filter(fields.$last, &owner.$last)?;
                $(if fields.$i.nullable {
                    update = update.set_null(fields.$i)?;
                })+
                update.set_null(fields.$last)
            }
        }
    };
}
association_widths!(nested_key);
