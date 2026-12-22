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
    pub(super) fn columns(&self) -> (Column<M, A>, Column<M, B>) {
        self.0
    }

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

type PairGroups<C, A, B, E> = Result<ChildGroups<C, (A, B)>, PreloadError<E>>;

/// Two required columns in declaration order.
pub type KeyPair<M, A, B> = RecordKey<(Column<M, A>, Column<M, B>)>;

/// Three required columns in declaration order.
pub type KeyTriple<M, A, B, C> = RecordKey<(Column<M, A>, Column<M, B>, Column<M, C>)>;

/// A parent and its children linked by two columns.
/// Back the link with a composite foreign key.
pub struct CompositeHasMany<P: Entity, C: Entity, A, B: ForeignKey> {
    pub(super) owner: KeyPair<P, A, B::Key>,
    pub(super) foreign: KeyPair<C, A, B::Key>,
}

/// The parent of a child linked by two columns.
pub struct CompositeBelongsTo<C: Entity, P: Entity, A, B: ForeignKey>(CompositeHasMany<P, C, A, B>);

impl<P: Entity, C: Entity, A: AssociationKey, B: AssociationKey> CompositeHasMany<P, C, A, B> {
    /// Map each parent column to its corresponding child column.
    pub fn new(owner: KeyPair<P, A, B>, foreign: KeyPair<C, A, B>) -> Self {
        Self { owner, foreign }
    }
}

impl<P: Entity, C: Entity, A: AssociationKey, B: AssociationKey>
    CompositeHasMany<P, C, A, Option<B>>
{
    /// Declare a nullable suffix or an all-or-none pair backed by MATCH FULL.
    pub fn optional(
        owner: KeyPair<P, A, B>,
        first: Column<C, A>,
        second: Column<C, B>,
    ) -> Result<Self, BuildError> {
        let table = C::table()?;
        check_mapping(&table, &first)?;
        check_mapping(&table, &second)?;
        if first.name == second.name {
            return Err(BuildError::DuplicateColumn);
        }
        if !second.nullable {
            return Err(BuildError::NotNullable);
        }
        Ok(Self {
            owner,
            foreign: RecordKey((first, second)),
        })
    }
}

impl<P: Entity, C: Entity, A: AssociationKey, B: ForeignKey> CompositeHasMany<P, C, A, B> {
    pub(super) fn link(&self, child: &C) -> Result<Option<(A, B::Key)>, BuildError> {
        let (first, second) = self.foreign.0;
        match (
            first.original(child)?.copied(),
            second.original(child)?.copied(),
        ) {
            (Some(a), Some(b)) => Ok(Some((a, b))),
            (Some(_), None) if !first.nullable && second.nullable => Ok(None),
            (None, None) if first.nullable && second.nullable => Ok(None),
            _ => Err(BuildError::PartialKey),
        }
    }

    /// Traverse the same link from child to parent.
    pub fn inverse(self) -> CompositeBelongsTo<C, P, A, B> {
        CompositeBelongsTo(self)
    }

    /// Build a bounded query for the children of one loaded parent.
    pub fn select(&self, parent: &P, limit: PageLimit) -> Result<Select<C>, BuildError> {
        let mut query = Select::new(C::table()?, limit);
        query.filter(self.foreign.predicate(self.owner.value(parent)?)?)?;
        Ok(query)
    }

    /// Bind both owner columns. The database rejects a stale parent.
    pub fn insert(&self, parent: &P) -> Result<Insert<C>, BuildError> {
        let (a, b) = self.owner.value(parent)?;
        let (first, second) = self.foreign.0;
        Ok(Insert::new(C::table()?)
            .set(first, &a)?
            .set(second, &b)?
            .protect_keys(first.name, Some(second.name)))
    }

    /// Insert a child whose key starts with the two owner columns, followed
    /// by one local ID. The declared column order must match the association.
    pub fn insert_with_key<T: AssociationKey>(
        &self,
        parent: &P,
        key: &KeyTriple<C, A, B::Key, T>,
        local: T,
    ) -> Result<Insert<C>, BuildError> {
        let (first, second) = self.foreign.0;
        let (a, b, _) = key.0;
        if a.name != first.name || b.name != second.name {
            return Err(BuildError::ProtectedColumn);
        }
        let (owner, scope) = self.owner.value(parent)?;
        key.insert((owner, scope, local))
    }

    /// Scope an edit by the parent pair and a locally unique child key. All three stay fixed.
    pub fn update_by_key<T: BindValue>(
        &self,
        parent: (A, B::Key),
        key: Column<C, T>,
        value: &T,
    ) -> Result<Update<C>, BuildError> {
        let update = self.foreign.update(parent)?.filter(key, value)?;
        Ok(update.protect_child(key.name))
    }

    /// Delete a child only when the full parent pair matches.
    pub fn delete_by_key<T: BindValue>(
        &self,
        parent: (A, B::Key),
        key: Column<C, T>,
        value: &T,
    ) -> Result<Delete<C>, BuildError> {
        self.foreign.delete(parent)?.filter(key, value)
    }
}

impl<C: Entity, P: Entity, A: AssociationKey, B: AssociationKey> CompositeBelongsTo<C, P, A, B> {
    /// Build a unique lookup using both foreign key values.
    pub fn select(&self, child: &C) -> Result<Select<P>, BuildError> {
        self.0.owner.select(self.0.foreign.value(child)?)
    }
}

impl<C: Entity, P: Entity, A: AssociationKey, B: AssociationKey>
    CompositeBelongsTo<C, P, A, Option<B>>
{
    /// Skip the query when the association is absent.
    pub fn select(&self, child: &C) -> Result<Option<Select<P>>, BuildError> {
        self.0
            .link(child)?
            .map(|key| self.0.owner.select(key))
            .transpose()
    }
}

impl<P: Entity, C: Entity, A: AssociationKey, B: ForeignKey> From<CompositeHasMany<P, C, A, B>>
    for JoinKeys<P, C>
{
    fn from(relation: CompositeHasMany<P, C, A, B>) -> Self {
        let (one, two) = relation.owner.0;
        let (left, right) = relation.foreign.0;
        Self::new(one, left).and(two, right)
    }
}

impl<C: Entity, P: Entity, A: AssociationKey, B: ForeignKey> From<CompositeBelongsTo<C, P, A, B>>
    for JoinKeys<C, P>
{
    fn from(relation: CompositeBelongsTo<C, P, A, B>) -> Self {
        let (one, two) = relation.0.owner.0;
        let (left, right) = relation.0.foreign.0;
        Self::new(left, one).and(right, two)
    }
}

// Both arrays come from the same ordered pairs. No cross product is valid.
impl<M: Entity, A: AssociationKey, B: AssociationKey> KeyPair<M, A, B> {
    fn restrict(&self, query: &mut Select<M>, keys: &[(A, B)]) -> Result<(), BuildError> {
        if query.dialect() != Dialect::Postgres {
            return Err(BuildError::UnsupportedDialect);
        }
        let (first, second) = self.0;
        query.filter(Predicate::any_pair(first, second, keys))?;
        Ok(())
    }
}

impl<P: Entity, C: Entity, A: AssociationKey, B: ForeignKey> CompositeHasMany<P, C, A, B> {
    /// One child page across up to 64 distinct parent pairs, in parent input order.
    pub fn preload_many<E, F>(
        &self,
        parents: &[P],
        query: Select<C>,
        execute: F,
    ) -> PairGroups<C, A, B::Key, E>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        self.preload_page(parents, query, false, execute)
    }

    pub(super) fn foreign_columns(&self) -> [&'static str; 2] {
        let (first, second) = self.foreign.0;
        [first.name, second.name]
    }

    pub(super) fn preload_page<E, F>(
        &self,
        parents: &[P],
        mut query: Select<C>,
        ranked: bool,
        execute: F,
    ) -> PairGroups<C, A, B::Key, E>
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
            let key = self.owner.value(parent).map_err(PreloadError::Build)?;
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
            .restrict(&mut query, &keys)
            .map_err(PreloadError::Build)?;
        let rows = if ranked {
            query.fetch_ranked(
                &self.foreign_columns(),
                parents.len() as u16 * limit,
                execute,
            )
        } else {
            query.fetch(execute)
        }
        .map_err(PreloadError::Fetch)?;
        for (row, child) in rows.into_iter().enumerate() {
            let key = self.foreign.value(&child).map_err(PreloadError::Build)?;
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

impl<C: Entity, P: Entity, A: AssociationKey, B: ForeignKey> CompositeBelongsTo<C, P, A, B> {
    /// Resolve at most 64 children, sharing one parent per complete pair.
    pub fn preload_many<E, F>(
        &self,
        children: &[C],
        mut query: Select<P>,
        execute: F,
    ) -> Result<LoadedParents<P, B::Link>, PreloadError<E>>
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
                .restrict(&mut query, &keys)
                .map_err(PreloadError::Build)?;
            let (first, second) = owner.0;
            query
                .fetch_singular(&[first.name, second.name], keys.len(), execute)
                .map_err(PreloadError::Fetch)?
        };
        let mut slots = vec![None; keys.len()];
        for (row, parent) in parents.iter().enumerate() {
            let key = owner.value(parent).map_err(PreloadError::Build)?;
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
            child_to_parent.push(B::link(slot).ok_or(PreloadError::MissingParent { child })?);
        }
        Ok(LoadedParents {
            parents,
            child_to_parent,
        })
    }
}
