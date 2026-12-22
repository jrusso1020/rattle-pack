//! Named identities declared by model!. Uniqueness belongs to the database.
use super::{
    association::MAX_CHILDREN, database::ChildGroups, verified, AssociationKey, BindValue,
    BuildError, Column, Conflict, Delete, Dialect, Entity, ForeignKey, Insert, JoinKeys, Loaded,
    LoadedParents, Model, PageLimit, Predicate, PreloadError, RawRows, Select, Table, Update,
};

/// One to eight required Id or Uuid components, in declaration order.
/// Use a primary or unique constraint for each declared key.
#[must_use]
pub struct RecordKey<C>(C);

impl<C: Copy> RecordKey<C> {
    pub(super) fn columns(&self) -> C {
        self.0
    }
}

fn check<M: Entity, T>(table: &Table<M>, column: &Column<M, T>) -> Result<(), BuildError> {
    if column.nullable {
        return Err(BuildError::NullKey);
    }
    check_mapping(table, column)
}

fn check_mapping<M: Entity, T>(table: &Table<M>, column: &Column<M, T>) -> Result<(), BuildError> {
    if column.reader.is_none() {
        return Err(BuildError::MissingReader);
    }
    if !table.columns.contains(&column.name) {
        return Err(BuildError::UnknownColumn);
    }
    Ok(())
}

fn value<M: Model, T: Copy>(column: &Column<M, T>, row: &M) -> Result<T, BuildError> {
    column.original(row)?.copied().ok_or(BuildError::NullKey)
}

fn lookup<M: Entity>(predicate: Predicate<M>) -> Result<Select<M>, BuildError> {
    // Leave room to detect a violated uniqueness assumption.
    let mut query = Select::new(M::table()?, PageLimit::new(2).unwrap());
    query.filter(predicate)?;
    Ok(query)
}

impl<M: Entity, A: AssociationKey> RecordKey<Column<M, A>> {
    /// Declare a single required identity column.
    pub fn single(column: Column<M, A>) -> Result<Self, BuildError> {
        check(&M::table()?, &column)?;
        Ok(Self(column))
    }
    /// Read this key from a loaded record.
    pub fn value(&self, row: &M) -> Result<A, BuildError> {
        value(&self.0, row)
    }
    /// Match this identity inside another query.
    pub fn predicate(&self, key: A) -> Result<Predicate<M>, BuildError> {
        Ok(self.0.eq(&key))
    }
    /// Build a unique lookup for Database::optional.
    pub fn select(&self, key: A) -> Result<Select<M>, BuildError> {
        lookup(self.predicate(key)?)
    }
    /// Bind the identity on insert. Generated columns remain read-only.
    pub fn insert(&self, key: A) -> Result<Insert<M>, BuildError> {
        Ok(Insert::new(M::table()?)
            .set(self.0, &key)?
            .protect_identity(&[self.0.name]))
    }
    /// Target the declared unique column for an upsert.
    pub fn conflict(&self) -> Result<Conflict<M>, BuildError> {
        Ok(Conflict::on(self.0))
    }
    /// Scope an update and prevent changes to the identity column.
    pub fn update(&self, key: A) -> Result<Update<M>, BuildError> {
        Ok(Update::new(M::table()?, self.0, &key)?.protect_keys(self.0.name, None))
    }
    /// Delete by identity.
    pub fn delete(&self, key: A) -> Result<Delete<M>, BuildError> {
        Delete::new(M::table()?, self.0, &key)
    }
}

impl<M: Entity, A: AssociationKey, B: AssociationKey> KeyPair<M, A, B> {
    /// Declare two distinct required columns.
    pub fn pair(first: Column<M, A>, second: Column<M, B>) -> Result<Self, BuildError> {
        Self::composite((first, second))
    }
}

// Match the tuple widths accepted by the batch cursor. Each method walks
// the same fields in declaration order, including the conflict protections.
macro_rules! composite_key {
    ($($ty:ident $i:tt),+) => {
        impl<M: Entity, A: AssociationKey, $($ty: AssociationKey),+>
            RecordKey<(Column<M, A>, $(Column<M, $ty>,)+)>
        {
            /// Check the record mapping before accepting a composite identity.
            pub fn composite(columns: (Column<M, A>, $(Column<M, $ty>,)+)) -> Result<Self, BuildError> {
                let table = M::table()?;
                check(&table, &columns.0)?;
                $(check(&table, &columns.$i)?;)+
                let names = [columns.0.name, $(columns.$i.name,)+];
                for (index, name) in names.iter().enumerate() {
                    if names[..index].contains(name) {
                        return Err(BuildError::DuplicateColumn);
                    }
                }
                Ok(Self(columns))
            }

            /// Read the complete identity from a loaded record.
            pub fn value(&self, row: &M) -> Result<(A, $($ty,)+), BuildError> {
                let columns = &self.0;
                Ok((value(&columns.0, row)?, $(value(&columns.$i, row)?,)+))
            }

            /// Match every component in a single predicate group.
            pub fn predicate(&self, key: (A, $($ty,)+)) -> Result<Predicate<M>, BuildError> {
                let columns = &self.0;
                let predicate = columns.0.eq(&key.0);
                $(let predicate = predicate.and(columns.$i.eq(&key.$i))?;)+
                Ok(predicate)
            }

            /// Build a unique lookup for Database::optional.
            pub fn select(&self, key: (A, $($ty,)+)) -> Result<Select<M>, BuildError> {
                lookup(self.predicate(key)?)
            }

            /// Bind and protect every component. Generated columns remain read-only.
            pub fn insert(&self, key: (A, $($ty,)+)) -> Result<Insert<M>, BuildError> {
                let columns = &self.0;
                Ok(Insert::new(M::table()?).set(columns.0, &key.0)?
                    $(.set(columns.$i, &key.$i)?)+
                    .protect_identity(&[columns.0.name, $(columns.$i.name,)+]))
            }

            /// Target a matching unique index without restating its columns.
            pub fn conflict(&self) -> Result<Conflict<M>, BuildError> {
                let columns = &self.0;
                let target = Conflict::on(columns.0);
                $(let target = target.and(columns.$i)?;)+
                Ok(target)
            }

            /// Scope an update and prevent changes to the identity columns.
            pub fn update(&self, key: (A, $($ty,)+)) -> Result<Update<M>, BuildError> {
                let columns = &self.0;
                Ok(Update::new(M::table()?, columns.0, &key.0)?
                    $(.filter(columns.$i, &key.$i)?)+
                    .protect_identity(&[columns.0.name, $(columns.$i.name,)+]))
            }

            /// Delete only the row matching every component.
            pub fn delete(&self, key: (A, $($ty,)+)) -> Result<Delete<M>, BuildError> {
                let columns = &self.0;
                let delete = Delete::new(M::table()?, columns.0, &key.0)?;
                $(let delete = delete.filter(columns.$i, &key.$i)?;)+
                Ok(delete)
            }
        }
    };
}
composite_key!(B 1);
composite_key!(B 1, C 2);
composite_key!(B 1, C 2, D 3);
composite_key!(B 1, C 2, D 3, E 4);
composite_key!(B 1, C 2, D 3, E 4, F 5);
composite_key!(B 1, C 2, D 3, E 4, F 5, G 6);
composite_key!(B 1, C 2, D 3, E 4, F 5, G 6, H 7);

/// Two required columns in declaration order.
pub type KeyPair<M, A, B> = RecordKey<(Column<M, A>, Column<M, B>)>;

/// Three required columns in declaration order.
pub type KeyTriple<M, A, B, C> = RecordKey<(Column<M, A>, Column<M, B>, Column<M, C>)>;

/// A two-column association, optionally nullable on the child.
pub type CompositeHasMany<P, C, A, B> = KeyedHasMany<P, C, (A, B)>;
/// The inverse of a two-column association.
pub type CompositeBelongsTo<C, P, A, B> = KeyedBelongsTo<C, P, (A, B)>;

/// A has-many link declared with two to eight ordered column pairs.
pub struct KeyedHasMany<P: Entity, C: Entity, K: TupleKey<P, C>> {
    pub(super) owner: RecordKey<K::Owner>,
    pub(super) foreign: RecordKey<K::Foreign>,
}

/// A parent reached through every component of a composite foreign key.
pub struct KeyedBelongsTo<C: Entity, P: Entity, K: TupleKey<P, C>>(KeyedHasMany<P, C, K>);

// Rattle proofs can use ordinary associated types in fields. Bind both
// models here so the stored column tuples need no generic associated type.
// The last field can be optional on the child. Value is always complete.
#[doc(hidden)]
pub trait TupleKey<P: Entity, C: Entity> {
    type Last: ForeignKey;
    type Value: Copy + Eq;
    type Names: AsRef<[&'static str]>;
    type Owner: TupleColumns<P, Self::Value, Self::Names>;
    type Foreign: TupleColumns<C, Self::Value, Self::Names>;
    fn join(owner: Self::Owner, foreign: Self::Foreign) -> JoinKeys<P, C>;
    fn inverse(foreign: Self::Foreign, owner: Self::Owner) -> JoinKeys<C, P>;
    fn bindings(value: Self::Value) -> Vec<Vec<u8>>;
}

// Both ends read and filter their own model using the same key order.
#[doc(hidden)]
pub trait TupleColumns<M: Entity, V, N>: Copy {
    fn names(&self) -> N;
    fn read_key(&self, row: &M) -> Result<V, BuildError>;
    fn read_link(&self, row: &M) -> Result<Option<V>, BuildError>;
    fn restrict(&self, query: &mut Select<M>, keys: &[V]) -> Result<(), BuildError>;
}

// Keep the component order identical for joins, zipped array filters and
// writes. All widths share the grouping, ranking and validation loops below.
macro_rules! association_tuple {
    ($($t:ident $i:tt),+; $last:tt) => {
        impl<P: Entity, C: Entity, $($t: AssociationKey,)+ F: ForeignKey>
            TupleKey<P, C> for ($($t,)+ F)
        {
            type Last = F;
            type Value = ($($t,)+ F::Key);
            type Names = [&'static str; $last + 1];
            type Owner = ($(Column<P, $t>,)+ Column<P, F::Key>);
            type Foreign = ($(Column<C, $t>,)+ Column<C, F::Key>);
            fn join(owner: Self::Owner, foreign: Self::Foreign) -> JoinKeys<P, C> {
                association_tuple!(@join owner foreign $($i,)+ $last)
            }
            fn inverse(foreign: Self::Foreign, owner: Self::Owner) -> JoinKeys<C, P> {
                association_tuple!(@join foreign owner $($i,)+ $last)
            }
            fn bindings(value: Self::Value) -> Vec<Vec<u8>> {
                vec![$(value.$i.to_bind_bytes(),)+ value.$last.to_bind_bytes()]
            }
        }

        impl<M: Entity, $($t: AssociationKey,)+ F: AssociationKey>
            TupleColumns<M, ($($t,)+ F), [&'static str; $last + 1]>
            for ($(Column<M, $t>,)+ Column<M, F>)
        {
            fn names(&self) -> [&'static str; $last + 1] {
                [$(self.$i.name,)+ self.$last.name]
            }
            fn read_key(&self, row: &M) -> Result<($($t,)+ F), BuildError> {
                RecordKey(*self).value(row)
            }
            fn read_link(&self, row: &M) -> Result<Option<($($t,)+ F)>, BuildError> {
                if self.$last.nullable {
                    let absent = self.$last.original(row)?.is_none();
                    $(if self.$i.nullable && self.$i.original(row)?.is_none() != absent {
                        return Err(BuildError::PartialKey);
                    })+
                    if absent {
                        return Ok(None);
                    }
                }
                self.read_key(row).map(Some)
            }
            fn restrict(&self, query: &mut Select<M>, keys: &[($($t,)+ F)]) -> Result<(), BuildError> {
                if query.dialect() != Dialect::Postgres {
                    return Err(BuildError::UnsupportedDialect);
                }
                query.filter(Predicate::any_tuple([
                    $(self.$i.key_array(keys.iter().map(|k| k.$i)),)+
                    self.$last.key_array(keys.iter().map(|k| k.$last)),
                ]))?;
                Ok(())
            }
        }

        impl<P: Entity, C: Entity, $($t: AssociationKey,)+ F: AssociationKey>
            KeyedHasMany<P, C, ($($t,)+ F)>
        {
            /// Map required key columns in declaration order.
            pub fn new(
                owner: RecordKey<($(Column<P, $t>,)+ Column<P, F>)>,
                foreign: RecordKey<($(Column<C, $t>,)+ Column<C, F>)>,
            ) -> Self {
                Self { owner, foreign }
            }

            #[doc(hidden)]
            pub fn from_columns(
                owner: ($(Column<P, $t>,)+ Column<P, F>),
                foreign: ($(Column<C, $t>,)+ Column<C, F>),
            ) -> Result<Self, BuildError> {
                Ok(Self::new(
                    RecordKey::<($(Column<P, $t>,)+ Column<P, F>)>::composite(owner)?,
                    RecordKey::<($(Column<C, $t>,)+ Column<C, F>)>::composite(foreign)?,
                ))
            }
        }

        impl<P: Entity, C: Entity, $($t: AssociationKey,)+ F: AssociationKey>
            KeyedHasMany<P, C, ($($t,)+ Option<F>)>
        {
            #[doc(hidden)]
            pub fn from_columns(
                owner: ($(Column<P, $t>,)+ Column<P, F>),
                foreign: ($(Column<C, $t>,)+ Column<C, F>),
            ) -> Result<Self, BuildError> {
                let owner = RecordKey::<($(Column<P, $t>,)+ Column<P, F>)>::composite(owner)?;
                Self::with_nullable_key(owner, foreign)
            }

            fn with_nullable_key(
                owner: RecordKey<($(Column<P, $t>,)+ Column<P, F>)>,
                foreign: ($(Column<C, $t>,)+ Column<C, F>),
            ) -> Result<Self, BuildError> {
                let table = C::table()?;
                $(check_mapping(&table, &foreign.$i)?;)+
                check_mapping(&table, &foreign.$last)?;
                let columns = [ $((foreign.$i.name, foreign.$i.nullable),)+
                    (foreign.$last.name, foreign.$last.nullable) ];
                check_suffix(&columns)?;
                Ok(Self { owner, foreign: RecordKey(foreign) })
            }
        }

        impl<C: Entity, P: Entity, $($t: AssociationKey,)+ F: AssociationKey>
            KeyedBelongsTo<C, P, ($($t,)+ Option<F>)>
        {
            /// Skip the lookup for a wholly absent nullable suffix.
            pub fn select(&self, child: &C) -> Result<Option<Select<P>>, BuildError> {
                self.0.link(child)?.map(|key| self.0.owner_key().select(key)).transpose()
            }
        }

        impl<C: Entity, P: Entity, $($t: AssociationKey,)+ F: AssociationKey>
            KeyedBelongsTo<C, P, ($($t,)+ F)>
        {
            /// Build a unique lookup using the complete foreign key.
            pub fn select(&self, child: &C) -> Result<Select<P>, BuildError> {
                self.0.owner_key().select(self.0.foreign_key().value(child)?)
            }
        }

        impl<P: Entity, C: Entity, $($t: AssociationKey,)+ F: ForeignKey>
            KeyedHasMany<P, C, ($($t,)+ F)>
        {
            // Spell out the tuple before dispatching to the overloaded RecordKey
            // methods. Rattle cannot select an arity from the associated type alone.
            pub(crate) fn owner_key(&self) -> &RecordKey<($(Column<P, $t>,)+ Column<P, F::Key>)> {
                &self.owner
            }

            pub(crate) fn foreign_key(&self) -> &RecordKey<($(Column<C, $t>,)+ Column<C, F::Key>)> {
                &self.foreign
            }

            /// Build a bounded query for one parent's children.
            pub fn select(&self, parent: &P, limit: PageLimit) -> Result<Select<C>, BuildError> {
                let mut query = Select::new(C::table()?, limit);
                query.filter(self.foreign_key().predicate(self.owner_key().value(parent)?)?)?;
                Ok(query)
            }
            /// Bind and protect every owner column.
            pub fn insert(&self, parent: &P) -> Result<Insert<C>, BuildError> {
                self.foreign_key().insert(self.owner_key().value(parent)?)
            }
            /// Scope an edit to the owner and a locally unique child field. Protect both keys.
            pub fn update_by_key<T: BindValue>(&self, parent: ($($t,)+ F::Key), key: Column<C, T>, value: &T)
                -> Result<Update<C>, BuildError> {
                let update = self.foreign_key().update(parent)?.filter(key, value)?;
                Ok(update.protect_child(key.name))
            }
            /// Delete a child only when the entire owner key matches.
            pub fn delete_by_key<T: BindValue>(&self, parent: ($($t,)+ F::Key), key: Column<C, T>, value: &T)
                -> Result<Delete<C>, BuildError> {
                self.foreign_key().delete(parent)?.filter(key, value)
            }
            association_tuple!(@insert $last; $($t $i),+);
        }
    };
    (@join $left:ident $right:ident $first:tt, $($i:tt),+) => {
        JoinKeys::new($left.$first, $right.$first)$(.and($left.$i, $right.$i))+
    };
    // RecordKey stops at eight components, leaving no room for a ninth.
    (@insert 7; $($t:ident $i:tt),+) => {};
    (@insert $last:tt; $($t:ident $i:tt),+) => {
        /// Insert using a child identity made of the foreign key and a local ID.
        pub fn insert_with_key<T: AssociationKey>(&self, parent: &P,
            key: &RecordKey<($(Column<C, $t>,)+ Column<C, F::Key>, Column<C, T>)>, local: T)
            -> Result<Insert<C>, BuildError> {
            if $(key.0.$i.name != self.foreign.0.$i.name ||)+ key.0.$last.name != self.foreign.0.$last.name {
                return Err(BuildError::ProtectedColumn);
            }
            let owner = self.owner_key().value(parent)?;
            key.insert(($(owner.$i,)+ owner.$last, local))
        }
    };
}
macro_rules! association_widths {
    ($apply:ident) => {
        $apply!(K0 0; 1);
        $apply!(K0 0, K1 1; 2);
        $apply!(K0 0, K1 1, K2 2; 3);
        $apply!(K0 0, K1 1, K2 2, K3 3; 4);
        $apply!(K0 0, K1 1, K2 2, K3 3, K4 4; 5);
        $apply!(K0 0, K1 1, K2 2, K3 3, K4 4, K5 5; 6);
        $apply!(K0 0, K1 1, K2 2, K3 3, K4 4, K5 5, K6 6; 7);
    };
}
pub(crate) use association_widths;
association_widths!(association_tuple);

impl<P: Entity, C: Entity, A: AssociationKey, B: AssociationKey>
    CompositeHasMany<P, C, A, Option<B>>
{
    /// Declare a nullable suffix or an all-or-none pair backed by MATCH FULL.
    pub fn optional(
        owner: KeyPair<P, A, B>,
        first: Column<C, A>,
        second: Column<C, B>,
    ) -> Result<Self, BuildError> {
        Self::with_nullable_key(owner, (first, second))
    }
}

fn check_suffix(columns: &[(&str, bool)]) -> Result<(), BuildError> {
    let mut optional = false;
    for (index, &(name, nullable)) in columns.iter().enumerate() {
        if columns[..index]
            .iter()
            .any(|&(previous, _)| previous == name)
        {
            return Err(BuildError::DuplicateColumn);
        }
        if optional && !nullable {
            return Err(BuildError::PartialKey);
        }
        optional = nullable;
    }
    if !optional {
        return Err(BuildError::NotNullable);
    }
    Ok(())
}

impl<P: Entity, C: Entity, K: TupleKey<P, C>> From<KeyedHasMany<P, C, K>> for JoinKeys<P, C> {
    fn from(relation: KeyedHasMany<P, C, K>) -> Self {
        K::join(relation.owner.0, relation.foreign.0)
    }
}

impl<C: Entity, P: Entity, K: TupleKey<P, C>> From<KeyedBelongsTo<C, P, K>> for JoinKeys<C, P> {
    fn from(relation: KeyedBelongsTo<C, P, K>) -> Self {
        K::inverse(relation.0.foreign.0, relation.0.owner.0)
    }
}

impl<P: Entity, C: Entity, K: TupleKey<P, C>> KeyedHasMany<P, C, K> {
    pub(super) fn link(&self, child: &C) -> Result<Option<K::Value>, BuildError> {
        self.foreign.0.read_link(child)
    }

    /// Traverse the same link from child to parent.
    pub fn inverse(self) -> KeyedBelongsTo<C, P, K> {
        KeyedBelongsTo(self)
    }

    /// One child page across up to 64 distinct parents, in parent input order.
    pub fn preload_many<E, F>(
        &self,
        parents: &[P],
        query: Select<C>,
        execute: F,
    ) -> Result<ChildGroups<C, K::Value>, PreloadError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        self.preload_page(parents, query, false, execute)
    }

    pub(super) fn foreign_columns(&self) -> K::Names {
        self.foreign.0.names()
    }

    pub(super) fn preload_page<E, F>(
        &self,
        parents: &[P],
        mut query: Select<C>,
        ranked: bool,
        execute: F,
    ) -> Result<ChildGroups<C, K::Value>, PreloadError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        if parents.is_empty() {
            return Ok(Vec::new());
        }
        let limit = query.max_rows();
        let max = if ranked {
            MAX_CHILDREN / usize::from(limit)
        } else {
            MAX_CHILDREN
        };
        if parents.len() > max {
            return Err(PreloadError::TooManyParents { max });
        }
        let mut keys = Vec::with_capacity(parents.len());
        let mut groups = Vec::with_capacity(parents.len());
        for (index, parent) in parents.iter().enumerate() {
            let key = self.owner.0.read_key(parent).map_err(PreloadError::Build)?;
            if keys.contains(&key) {
                return Err(PreloadError::DuplicateRequestedParent { index });
            }
            keys.push(key);
            groups.push(Loaded {
                parent: key,
                rows: Vec::new(),
            });
        }
        self.foreign
            .0
            .restrict(&mut query, &keys)
            .map_err(PreloadError::Build)?;
        let rows = if ranked {
            query.fetch_ranked(
                self.foreign_columns().as_ref(),
                parents.len() as u16 * limit,
                execute,
            )
        } else {
            query.fetch(execute)
        }
        .map_err(PreloadError::Fetch)?;
        for (row, child) in rows.into_iter().enumerate() {
            let key = self
                .foreign
                .0
                .read_key(&child)
                .map_err(PreloadError::Build)?;
            let index = keys
                .iter()
                .position(|k| *k == key)
                .ok_or(PreloadError::UnexpectedChild { row })?;
            if ranked && groups[index].rows.len() >= usize::from(limit) {
                return Err(PreloadError::ChildLimitExceeded {
                    parent: index,
                    limit,
                });
            }
            groups[index].rows.push(child);
        }
        Ok(groups)
    }
}

impl<C: Entity, P: Entity, K: TupleKey<P, C>> KeyedBelongsTo<C, P, K> {
    /// Resolve at most 64 children, sharing one parent per complete key.
    pub fn preload_many<E, F>(
        &self,
        children: &[C],
        mut query: Select<P>,
        execute: F,
    ) -> Result<LoadedParents<P, <K::Last as ForeignKey>::Link>, PreloadError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        if children.is_empty() {
            return Ok(LoadedParents {
                parents: vec![],
                child_to_parent: vec![],
            });
        }
        if children.len() > MAX_CHILDREN {
            return Err(PreloadError::TooManyChildren { max: MAX_CHILDREN });
        }
        let mut keys = Vec::new();
        let mut requested = Vec::with_capacity(children.len());
        for child in children {
            let Some(key) = self.0.link(child).map_err(PreloadError::Build)? else {
                requested.push(None);
                continue;
            };
            let index = if let Some(i) = keys.iter().position(|k| *k == key) {
                i
            } else {
                keys.push(key);
                keys.len() - 1
            };
            requested.push(Some(index));
        }
        if !verified::within_page(keys.len(), query.max_rows()) {
            return Err(PreloadError::ParentLimitTooSmall {
                required: keys.len(),
                limit: query.max_rows(),
            });
        }
        let owner = &self.0.owner;
        let parents = if keys.is_empty() {
            Vec::new()
        } else {
            owner
                .0
                .restrict(&mut query, &keys)
                .map_err(PreloadError::Build)?;
            query
                .fetch_singular(owner.0.names().as_ref(), keys.len(), execute)
                .map_err(PreloadError::Fetch)?
        };
        let mut slots = vec![None; keys.len()];
        for (row, parent) in parents.iter().enumerate() {
            let key = owner.0.read_key(parent).map_err(PreloadError::Build)?;
            let i = keys
                .iter()
                .position(|k| *k == key)
                .ok_or(PreloadError::UnexpectedParent { row })?;
            if slots[i].replace(row).is_some() {
                return Err(PreloadError::DuplicateReturnedParent { row });
            }
        }
        let mut child_to_parent = Vec::with_capacity(requested.len());
        for (child, i) in requested.into_iter().enumerate() {
            let slot = match i {
                Some(i) => Some(slots[i].ok_or(PreloadError::MissingParent { child })?),
                None => None,
            };
            child_to_parent.push(K::Last::link(slot).ok_or(PreloadError::MissingParent { child })?);
        }
        Ok(LoadedParents {
            parents,
            child_to_parent,
        })
    }
}
