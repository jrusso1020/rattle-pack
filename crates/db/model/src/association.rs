//! Typed association reads and parent-scoped writes.

use super::key::TupleKey;
use super::select::MAX_FILTER_BINDINGS;
use super::{
    verified, BindValue, BuildError, Column, Conflict, Delete, Dialect, Entity, FetchError, Id,
    Insert, KeyedBelongsTo, KeyedHasMany, Model, PageLimit, Predicate, RawRows, Select, Update,
    Uuid,
};

mod replace;
pub use replace::{LinkChanges, LinkSession, ReplaceError, ReplaceResult};

mod nested;
pub use nested::{
    ChildChange, CompositeNested, CompositeNestedChangeset, KeyedNested, KeyedNestedChangeset,
    Nested, NestedCast, NestedChangeset, NestedDraft, NestedError, NestedResult, NestedScope,
    NestedWrite, NestedWriteError,
};

pub(super) const MAX_CHILDREN: usize = 64;

enum ParentFilter {
    In,
    PostgresArray,
    Ranked,
    SqliteRanked,
    MysqlRanked,
    Singular,
}

/// A failure building, executing or checking a batched association load.
#[derive(Debug, PartialEq, Eq)]
pub enum PreloadError<E> {
    Build(BuildError),
    Fetch(FetchError<E>),
    TooManyParents { max: usize },
    TooManyChildren { max: usize },
    ParentLimitTooSmall { required: usize, limit: u16 },
    DuplicateRequestedParent { index: usize },
    DuplicateReturnedParent { row: usize },
    UnexpectedChild { row: usize },
    MultipleChildren { parent: usize },
    ChildLimitExceeded { parent: usize, limit: u16 },
    UnexpectedParent { row: usize },
    MissingParent { child: usize },
}

/// Children selected for one requested parent, in the adapter's row order.
pub struct Loaded<C, Key = Id> {
    pub parent: Key,
    pub rows: Vec<C>,
}

mod sealed {
    pub trait Key {}
    impl Key for super::Id {}
    impl Key for super::Uuid {}
}

/// Non-null identities whose canonical encoding is safe inside a bound
/// PostgreSQL array. Only Id and Uuid implement this trait.
pub trait AssociationKey: sealed::Key + BindValue + Copy + Ord {
    #[doc(hidden)]
    const UUID: bool;
    #[doc(hidden)]
    type Token;
    #[doc(hidden)]
    fn token(self) -> Self::Token;
    #[doc(hidden)]
    fn position(self, keys: &[Self::Token]) -> Option<usize>;
}

impl AssociationKey for Id {
    const UUID: bool = false;
    type Token = i64;
    fn token(self) -> i64 {
        self.get()
    }
    fn position(self, keys: &[i64]) -> Option<usize> {
        verified::parent_index(keys, self.get())
    }
}

impl AssociationKey for Uuid {
    const UUID: bool = true;
    type Token = Self;
    fn token(self) -> Self {
        self
    }
    fn position(self, keys: &[Self]) -> Option<usize> {
        keys.iter().position(|key| *key == self)
    }
}

/// Required foreign keys link to a row index. Optional keys can also be absent.
/// A present key must resolve to an actual row in either case.
pub trait ForeignKey: Copy + Into<Option<Self::Key>> {
    type Key: AssociationKey;
    type Link;
    /// Convert an already resolved index, or the absence of a foreign key.
    fn link(index: Option<usize>) -> Option<Self::Link>;
}

impl<T: AssociationKey> ForeignKey for T {
    type Key = T;
    type Link = usize;
    fn link(index: Option<usize>) -> Option<Self::Link> {
        index
    }
}

impl<T: AssociationKey> ForeignKey for Option<T> {
    type Key = T;
    type Link = Option<usize>;
    fn link(index: Option<usize>) -> Option<Self::Link> {
        Some(index)
    }
}

/// A parent-to-many-children relationship between two row models.
pub struct HasMany<P: Model, C: Model, K: ForeignKey = Id> {
    parent_key: fn(&P) -> K::Key,
    child_key: fn(&C) -> K,
    parent_column: Column<P, K::Key>,
    pub(super) foreign_column: Column<C, K::Key>,
}

impl<P: Model, C: Model, K: ForeignKey> HasMany<P, C, K> {
    pub fn new(
        parent_key: fn(&P) -> K::Key,
        child_key: fn(&C) -> K,
        parent_column: Column<P, K::Key>,
        foreign_column: Column<C, K::Key>,
    ) -> Self {
        Self {
            parent_key,
            child_key,
            parent_column,
            foreign_column,
        }
    }

    /// Load one bounded page of a parent's children.
    pub fn preload<E, F>(
        &self,
        parent: &P,
        query: Select<C>,
        execute: F,
    ) -> Result<Vec<C>, PreloadError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        self.preload_key((self.parent_key)(parent), query, execute)
    }

    pub(super) fn preload_key<E, F>(
        &self,
        id: K::Key,
        query: Select<C>,
        execute: F,
    ) -> Result<Vec<C>, PreloadError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        let mut groups =
            self.preload_keys(std::iter::once(id), query, ParentFilter::In, execute)?;
        Ok(groups.pop().expect("one group for one parent").rows)
    }

    /// Load one bounded page shared across the requested parents in one query.
    ///
    /// Groups follow parent input order and may be empty. The SELECT's limit
    /// applies across the batch. An empty input does not invoke the adapter.
    pub fn preload_many<E, F>(
        &self,
        parents: &[P],
        query: Select<C>,
        execute: F,
    ) -> Result<Vec<Loaded<C, K::Key>>, PreloadError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        self.preload_keys(
            parents.iter().map(self.parent_key),
            query,
            ParentFilter::In,
            execute,
        )
    }

    pub(super) fn preload_page<E, F>(
        &self,
        parents: &[P],
        query: Select<C>,
        per_parent: bool,
        execute: F,
    ) -> Result<Vec<Loaded<C, K::Key>>, PreloadError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        let filter = match (query.dialect(), per_parent) {
            (Dialect::Postgres, true) => ParentFilter::Ranked,
            (Dialect::Sqlite, true) => ParentFilter::SqliteRanked,
            (Dialect::Mysql, true) => ParentFilter::MysqlRanked,
            (Dialect::Postgres, false) => ParentFilter::PostgresArray,
            (Dialect::Sqlite, false) | (Dialect::Mysql, false) => ParentFilter::In,
        };
        self.preload_keys(parents.iter().map(self.parent_key), query, filter, execute)
    }

    fn preload_keys<E, F>(
        &self,
        parents: impl ExactSizeIterator<Item = K::Key>,
        mut query: Select<C>,
        filter: ParentFilter,
        execute: F,
    ) -> Result<Vec<Loaded<C, K::Key>>, PreloadError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        if parents.len() == 0 {
            return Ok(Vec::new());
        }
        let max = match filter {
            ParentFilter::In => MAX_FILTER_BINDINGS,
            ParentFilter::PostgresArray | ParentFilter::Singular => MAX_CHILDREN,
            ParentFilter::Ranked | ParentFilter::SqliteRanked | ParentFilter::MysqlRanked => {
                MAX_CHILDREN / usize::from(query.max_rows())
            }
        };
        if parents.len() > max {
            return Err(PreloadError::TooManyParents { max });
        }
        let mut ids = Vec::with_capacity(parents.len());
        let mut keys = Vec::with_capacity(parents.len());
        let mut groups = Vec::with_capacity(parents.len());
        for (index, id) in parents.enumerate() {
            if id.position(&keys).is_some() {
                return Err(PreloadError::DuplicateRequestedParent { index });
            }
            ids.push(id);
            keys.push(id.token());
            groups.push(Loaded {
                parent: id,
                rows: Vec::new(),
            });
        }
        match filter {
            ParentFilter::In | ParentFilter::SqliteRanked | ParentFilter::MysqlRanked => {
                query.where_in(&self.foreign_column, &ids)
            }
            ParentFilter::PostgresArray | ParentFilter::Ranked | ParentFilter::Singular => {
                query.filter(self.foreign_column.any_id(&ids))
            }
        }
        .map_err(PreloadError::Build)?;
        let limit = query.max_rows();
        let ranked = matches!(
            filter,
            ParentFilter::Ranked | ParentFilter::SqliteRanked | ParentFilter::MysqlRanked
        );
        let children = if ranked {
            // The parent count check above bounds this product by MAX_CHILDREN.
            query.fetch_ranked(
                &[self.foreign_column.name],
                ids.len() as u16 * limit,
                execute,
            )
        } else if matches!(filter, ParentFilter::Singular) {
            query.fetch_singular(&[self.foreign_column.name], ids.len(), execute)
        } else if query.dialect() != Dialect::Mysql {
            query.fetch(execute)
        } else {
            let dialect = query.dialect();
            let mut execute = Some(execute);
            super::ReadQuery::run(query, dialect, |sql, values, max| {
                execute.take().expect("single SELECT association read")(sql, values, max)
            })
        }
        .map_err(PreloadError::Fetch)?;
        for (row, child) in children.into_iter().enumerate() {
            let key = (self.child_key)(&child)
                .into()
                .ok_or(PreloadError::UnexpectedChild { row })?;
            let index = key
                .position(&keys)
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

impl<P: Entity, C: Entity, K: ForeignKey> HasMany<P, C, K> {
    /// Build a child insert using a loaded parent's key. No parent lookup occurs.
    /// The database foreign key enforces that the parent still exists.
    pub fn insert(self, parent: &P) -> Result<Insert<C>, BuildError> {
        let owner = self.foreign_column.name;
        let key = (self.parent_key)(parent);
        let insert = Insert::new(C::table()?).set(self.foreign_column, &key)?;
        Ok(insert.protect_keys(owner, None))
    }

    /// Insert a child whose key is (parent, local ID). The first key column
    /// must be the declared foreign key. Both values are protected.
    pub fn insert_with_key<T: AssociationKey>(
        self,
        parent: &P,
        key: &super::KeyPair<C, K::Key, T>,
        local: T,
    ) -> Result<Insert<C>, BuildError> {
        if key.columns().0.name != self.foreign_column.name {
            return Err(BuildError::ProtectedColumn);
        }
        key.insert(((self.parent_key)(parent), local))
    }

    /// Build an INSERT … SELECT using the declared unique parent key.
    /// When no parent matches, submitting the insert returns Ok(None).
    pub fn insert_by_key(self, parent: K::Key) -> Result<Insert<C>, BuildError> {
        let owner = self.foreign_column.name;
        let insert = Insert::new(C::table()?).set_from(
            self.foreign_column,
            P::table()?,
            self.parent_column,
            &parent,
        )?;
        Ok(insert.protect_keys(owner, None))
    }

    /// Scope a child update by both its key and the declared parent link.
    /// Choose a child key unique within the parent. Both keys stay fixed.
    pub fn update_by_key<T: BindValue>(
        self,
        parent: K::Key,
        key: Column<C, T>,
        value: &T,
    ) -> Result<Update<C>, BuildError> {
        let owner = self.foreign_column.name;
        let update = Update::new(C::table()?, key, value)?.filter(self.foreign_column, &parent)?;
        Ok(update.protect_keys(owner, Some(key.name)))
    }

    /// Delete one child by its parent and a key unique within that parent.
    /// A missing child or a different owner yields no row.
    pub fn delete_by_key<T: BindValue>(
        &self,
        parent: K::Key,
        key: Column<C, T>,
        value: &T,
    ) -> Result<Delete<C>, BuildError> {
        Delete::new(C::table()?, key, value)?.filter(self.foreign_column, &parent)
    }
}

/// A zero-or-one child per parent. Back this relationship with a UNIQUE key.
pub struct HasOne<P: Model, C: Model, K: ForeignKey = Id>(HasMany<P, C, K>);

impl<P: Entity, C: Entity, K: ForeignKey> HasOne<P, C, K> {
    /// Build an insert with the loaded parent's key. A unique constraint
    /// rejects an existing child unless the caller chooses a conflict policy.
    pub fn insert(self, parent: &P) -> Result<Insert<C>, BuildError> {
        self.0.insert(parent)
    }

    /// Insert from a matching parent in one statement. A missing parent yields no row.
    pub fn insert_by_key(self, parent: K::Key) -> Result<Insert<C>, BuildError> {
        self.0.insert_by_key(parent)
    }

    /// Update this parent's current child. Add a child ID filter to guard against replacement.
    pub fn update(self, parent: &P) -> Result<Update<C>, BuildError> {
        let key = (self.0.parent_key)(parent);
        self.update_by_key(key)
    }

    /// Scope the update to the unique foreign key and protect it from reassignment.
    pub fn update_by_key(self, parent: K::Key) -> Result<Update<C>, BuildError> {
        let owner = self.0.foreign_column;
        let name = owner.name;
        Ok(Update::new(C::table()?, owner, &parent)?.protect_keys(name, None))
    }

    /// Delete this parent's current child. Add a child ID filter to guard against replacement.
    pub fn delete(self, parent: &P) -> Result<Delete<C>, BuildError> {
        let key = (self.0.parent_key)(parent);
        self.delete_by_key(key)
    }

    /// Delete the child identified by the unique foreign key. No match yields no row.
    pub fn delete_by_key(self, parent: K::Key) -> Result<Delete<C>, BuildError> {
        Delete::new(C::table()?, self.0.foreign_column, &parent)
    }
}

impl<P: Model, C: Model, K: ForeignKey> HasOne<P, C, K> {
    pub fn new(
        parent_key: fn(&P) -> K::Key,
        child_key: fn(&C) -> K,
        parent_column: Column<P, K::Key>,
        foreign_column: Column<C, K::Key>,
    ) -> Self {
        Self(HasMany::new(
            parent_key,
            child_key,
            parent_column,
            foreign_column,
        ))
    }

    pub fn preload<E, F>(
        &self,
        parent: &P,
        query: Select<C>,
        execute: F,
    ) -> Result<Option<C>, PreloadError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        let mut rows = self.preload_many(std::slice::from_ref(parent), query, execute)?;
        Ok(rows.pop().flatten())
    }

    /// Preserve parent order and allow one extra row to detect ambiguity.
    pub fn preload_many<E, F>(
        &self,
        parents: &[P],
        mut query: Select<C>,
        execute: F,
    ) -> Result<Vec<Option<C>>, PreloadError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        if parents.len() > MAX_FILTER_BINDINGS {
            return Err(PreloadError::TooManyParents {
                max: MAX_FILTER_BINDINGS,
            });
        }
        // At most 15 distinct parents. A 16th row proves a duplicate.
        query.with_limit(PageLimit::new((parents.len() + 1) as u16).unwrap());
        Self::single(self.0.preload_many(parents, query, execute)?)
    }

    pub(super) fn preload_page<E, F>(
        &self,
        parents: &[P],
        query: Select<C>,
        execute: F,
    ) -> Result<Vec<Option<C>>, PreloadError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        if query.dialect() != Dialect::Postgres {
            return self.preload_many(parents, query, execute);
        }
        Self::single(self.0.preload_keys(
            parents.iter().map(self.0.parent_key),
            query,
            ParentFilter::Singular,
            execute,
        )?)
    }

    fn single<E>(groups: Vec<Loaded<C, K::Key>>) -> Result<Vec<Option<C>>, PreloadError<E>> {
        let mut results = Vec::with_capacity(groups.len());
        for (parent, mut group) in groups.into_iter().enumerate() {
            if group.rows.len() > 1 {
                return Err(PreloadError::MultipleChildren { parent });
            }
            results.push(group.rows.pop());
        }
        Ok(results)
    }
}

/// Each parent row is stored once. The indexed links follow child input order.
pub struct LoadedParents<P, Link = usize> {
    pub parents: Vec<P>,
    pub child_to_parent: Vec<Link>,
}

/// A child-to-parent relationship between two row models.
pub struct BelongsTo<C: Model, P: Model, K: ForeignKey = Id> {
    child_key: fn(&C) -> K,
    parent_key: fn(&P) -> K::Key,
    foreign_column: Column<C, K::Key>,
    parent_column: Column<P, K::Key>,
}

impl<C: Model, P: Model, K: ForeignKey> BelongsTo<C, P, K> {
    pub fn new(
        child_key: fn(&C) -> K,
        parent_key: fn(&P) -> K::Key,
        foreign_column: Column<C, K::Key>,
        parent_column: Column<P, K::Key>,
    ) -> Self {
        Self {
            child_key,
            parent_key,
            foreign_column,
            parent_column,
        }
    }

    /// Load each distinct parent in one query and link every child to it.
    ///
    /// Up to 64 children may share the available filter bindings. Duplicate
    /// child keys share one parent result. Missing or unrelated rows are errors.
    pub fn preload_many<E, F>(
        &self,
        children: &[C],
        query: Select<P>,
        execute: F,
    ) -> Result<LoadedParents<P, K::Link>, PreloadError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        self.load(children, query, false, execute)
    }

    pub(super) fn preload_page<E, F>(
        &self,
        children: &[C],
        query: Select<P>,
        execute: F,
    ) -> Result<LoadedParents<P, K::Link>, PreloadError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        self.load(children, query, true, execute)
    }

    fn load<E, F>(
        &self,
        children: &[C],
        mut query: Select<P>,
        nested: bool,
        execute: F,
    ) -> Result<LoadedParents<P, K::Link>, PreloadError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        let array = nested && query.dialect() == Dialect::Postgres;
        if children.is_empty() {
            return Ok(LoadedParents {
                parents: Vec::new(),
                child_to_parent: Vec::new(),
            });
        }
        if children.len() > MAX_CHILDREN {
            return Err(PreloadError::TooManyChildren { max: MAX_CHILDREN });
        }
        let mut ids = Vec::new();
        let mut keys = Vec::new();
        let mut child_slots = Vec::with_capacity(children.len());
        for child in children {
            let Some(id) = (self.child_key)(child).into() else {
                child_slots.push(None);
                continue;
            };
            let slot = if let Some(existing) = id.position(&keys) {
                existing
            } else {
                if !array && keys.len() == MAX_FILTER_BINDINGS {
                    return Err(PreloadError::TooManyParents {
                        max: MAX_FILTER_BINDINGS,
                    });
                }
                let slot = keys.len();
                ids.push(id);
                keys.push(id.token());
                slot
            };
            child_slots.push(Some(slot));
        }
        if !nested && !verified::within_page(ids.len(), query.max_rows()) {
            return Err(PreloadError::ParentLimitTooSmall {
                required: ids.len(),
                limit: query.max_rows(),
            });
        }
        let parents = if ids.is_empty() {
            Vec::new()
        } else {
            if array {
                query.filter(self.parent_column.any_id(&ids))
            } else {
                query.where_in(&self.parent_column, &ids)
            }
            .map_err(PreloadError::Build)?;
            if nested {
                query.fetch_singular(&[self.parent_column.name], ids.len(), execute)
            } else {
                query.fetch(execute)
            }
            .map_err(PreloadError::Fetch)?
        };
        let mut parent_slots = vec![None; keys.len()];
        for (row, parent) in parents.iter().enumerate() {
            let id = (self.parent_key)(parent);
            let slot = id
                .position(&keys)
                .ok_or(PreloadError::UnexpectedParent { row })?;
            if parent_slots[slot].is_some() {
                return Err(PreloadError::DuplicateReturnedParent { row });
            }
            parent_slots[slot] = Some(row);
        }
        let mut child_to_parent = Vec::with_capacity(child_slots.len());
        for (child, slot) in child_slots.into_iter().enumerate() {
            let index = match slot {
                Some(i) => Some(parent_slots[i].ok_or(PreloadError::MissingParent { child })?),
                None => None,
            };
            child_to_parent.push(K::link(index).ok_or(PreloadError::MissingParent { child })?);
        }
        Ok(LoadedParents {
            parents,
            child_to_parent,
        })
    }
}

/// A many-to-many relationship through an explicit model with two required keys.
/// The owner key A and target key B are inferred independently from the two
/// declarations. Either may be an Id or a Uuid.
pub struct Through<P: Model, J: Model, T: Model, A: ForeignKey = Id, B: ForeignKey = Id> {
    links: HasMany<P, J, A>,
    targets: BelongsTo<J, T, B>,
}

impl<P: Model, J: Model, A: ForeignKey<Key = A, Link = usize>> HasMany<P, J, A> {
    /// Follow this relationship through the join model's target association.
    pub fn through<T: Model, B: ForeignKey<Key = B, Link = usize>>(
        self,
        targets: BelongsTo<J, T, B>,
    ) -> Through<P, J, T, A, B> {
        Through {
            links: self,
            targets,
        }
    }
}

impl<P: Model, J: Entity, T: Model, A: AssociationKey, B: AssociationKey> Through<P, J, T, A, B> {
    /// The two columns of the join table's unique key, in traversal order.
    pub fn link_key(&self) -> Result<Conflict<J>, BuildError> {
        Conflict::on(self.links.foreign_column).and(self.targets.foreign_column)
    }

    /// Build an insert for the link alone. Additional join fields can be set.
    pub fn attach(&self, parent: &P, target: &T) -> Result<Insert<J>, BuildError> {
        self.attach_by_keys(
            (self.links.parent_key)(parent),
            (self.targets.parent_key)(target),
        )
    }

    /// Bind both IDs directly. Use foreign keys to reject absent endpoints.
    pub fn attach_by_keys(&self, parent: A, target: B) -> Result<Insert<J>, BuildError> {
        let left = self.links.foreign_column;
        let right = self.targets.foreign_column;
        Ok(Insert::new(J::table()?)
            .set(left, &parent)?
            .set(right, &target)?
            .protect_keys(left.name, Some(right.name)))
    }

    /// Edit the join record without reassigning either endpoint.
    pub fn update_link(&self, parent: &P, target: &T) -> Result<Update<J>, BuildError> {
        self.update_link_by_keys(
            (self.links.parent_key)(parent),
            (self.targets.parent_key)(target),
        )
    }

    /// Require both endpoint keys. No matching link yields no row.
    pub fn update_link_by_keys(&self, parent: A, target: B) -> Result<Update<J>, BuildError> {
        let left = self.links.foreign_column;
        let right = self.targets.foreign_column;
        Ok(Update::new(J::table()?, left, &parent)?
            .filter(right, &target)?
            .protect_keys(left.name, Some(right.name)))
    }

    /// Remove only the link between these records.
    pub fn detach(&self, parent: &P, target: &T) -> Result<Delete<J>, BuildError> {
        self.detach_by_keys(
            (self.links.parent_key)(parent),
            (self.targets.parent_key)(target),
        )
    }

    /// Delete from the join table by both keys. Neither endpoint is deleted.
    pub fn detach_by_keys(&self, parent: A, target: B) -> Result<Delete<J>, BuildError> {
        Delete::new(J::table()?, self.links.foreign_column, &parent)?
            .filter(self.targets.foreign_column, &target)
    }
}

/// Targets are shared across parents. Indexes remain private and validated.
pub struct LoadedThrough<T, A = Id> {
    targets: Vec<T>,
    groups: Vec<Loaded<usize, A>>,
}

impl<T, A: AssociationKey> LoadedThrough<T, A> {
    /// Distinct target rows in the target query's order.
    pub fn targets(&self) -> &[T] {
        &self.targets
    }

    /// First occurrence of each target in link order for a requested parent.
    /// An empty group is distinct from a parent outside the batch.
    pub fn get(&self, parent: A) -> Option<Vec<&T>> {
        let group = self.groups.iter().find(|g| g.parent == parent)?;
        Some(
            group
                .rows
                .iter()
                .map(|&index| &self.targets[index])
                .collect(),
        )
    }
}

impl<P: Model, J: Model, T: Model, A: AssociationKey, B: AssociationKey> Through<P, J, T, A, B> {
    /// At most one bounded query for links and one for distinct targets.
    /// Filter and order the shared link page. Every target must resolve.
    pub fn preload_many<E, F>(
        &self,
        parents: &[P],
        links: Select<J>,
        targets: Select<T>,
        mut execute: F,
    ) -> Result<LoadedThrough<T, A>, PreloadError<E>>
    where
        F: FnMut(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        links
            .validate_transport(true)
            .map_err(PreloadError::Build)?;
        targets
            .validate_transport(true)
            .map_err(PreloadError::Build)?;
        let grouped = self.links.preload_many(parents, links, &mut execute)?;
        let mut junctions = Vec::new();
        let mut spans = Vec::with_capacity(grouped.len());
        for group in grouped {
            let start = junctions.len();
            junctions.extend(group.rows);
            spans.push((group.parent, start..junctions.len()));
        }
        let loaded = self.targets.preload_many(&junctions, targets, execute)?;
        let mut groups = Vec::with_capacity(spans.len());
        for (parent, span) in spans {
            let mut rows = Vec::new();
            for &index in &loaded.child_to_parent[span] {
                if !rows.contains(&index) {
                    rows.push(index);
                }
            }
            groups.push(Loaded { parent, rows });
        }
        Ok(LoadedThrough {
            targets: loaded.parents,
            groups,
        })
    }
}

/// The mapped columns of a declared relationship in traversal order.
pub struct JoinKeys<L: Model, R: Model> {
    pub(super) parts: Vec<JoinPart>,
    models: std::marker::PhantomData<(L, R)>,
}

#[derive(Clone, Copy)]
pub(super) struct JoinPart {
    pub(super) left: &'static str,
    pub(super) right: &'static str,
    pub(super) uuid: bool,
    pub(super) left_nullable: bool,
    pub(super) right_nullable: bool,
}

impl<L: Model, R: Model> JoinKeys<L, R> {
    pub(super) fn new<K: AssociationKey>(left: Column<L, K>, right: Column<R, K>) -> Self {
        Self {
            parts: Vec::new(),
            models: std::marker::PhantomData,
        }
        .and(left, right)
    }

    pub(super) fn and<K: AssociationKey>(
        mut self,
        left: Column<L, K>,
        right: Column<R, K>,
    ) -> Self {
        self.parts.push(JoinPart {
            left: left.name,
            right: right.name,
            uuid: K::UUID,
            left_nullable: left.nullable,
            right_nullable: right.nullable,
        });
        self
    }
}

impl<P: Model, C: Model, K: ForeignKey> From<HasMany<P, C, K>> for JoinKeys<P, C> {
    fn from(relation: HasMany<P, C, K>) -> Self {
        Self::new(relation.parent_column, relation.foreign_column)
    }
}

impl<P: Model, C: Model, K: ForeignKey> From<HasOne<P, C, K>> for JoinKeys<P, C> {
    fn from(relation: HasOne<P, C, K>) -> Self {
        relation.0.into()
    }
}

impl<C: Model, P: Model, K: ForeignKey> From<BelongsTo<C, P, K>> for JoinKeys<C, P> {
    fn from(relation: BelongsTo<C, P, K>) -> Self {
        Self::new(relation.foreign_column, relation.parent_column)
    }
}

// Reuse the same traversal direction and mapped keys as the join builder.
macro_rules! association_filters {
    ($relation:ident, $model:ident, $($k:ident : $bound:path),+) => {
        impl<L: $model, R: Entity, $($k: $bound),+> $relation<L, R, $($k),+> {
            /// Match each source record with at least one related row.
            pub fn exists(self) -> Result<Predicate<L>, BuildError> {
                Predicate::related(self.into(), None)
            }

            /// Require a related row satisfying the entire predicate.
            pub fn exists_where(self, condition: Predicate<R>) -> Result<Predicate<L>, BuildError> {
                Predicate::related(self.into(), Some(condition))
            }

            /// Match records without a related row, including absent optional keys.
            pub fn missing(self) -> Result<Predicate<L>, BuildError> {
                Ok(self.exists()?.negate())
            }
        }
    };
}

association_filters!(HasMany, Model, K: ForeignKey);
association_filters!(HasOne, Model, K: ForeignKey);
association_filters!(BelongsTo, Model, K: ForeignKey);
association_filters!(KeyedHasMany, Entity, K: TupleKey<L, R>);
association_filters!(KeyedBelongsTo, Entity, K: TupleKey<R, L>);

impl<P: Model, J: Entity, T: Entity, A: ForeignKey, B: ForeignKey> Through<P, J, T, A, B> {
    /// Require a link with a visible target.
    pub fn exists(self) -> Result<Predicate<P>, BuildError> {
        self.links.exists_where(self.targets.exists()?)
    }

    /// Require a link to a target satisfying the entire predicate.
    pub fn exists_where(self, condition: Predicate<T>) -> Result<Predicate<P>, BuildError> {
        self.links
            .exists_where(self.targets.exists_where(condition)?)
    }

    /// Match records without a visible target through the link table.
    pub fn missing(self) -> Result<Predicate<P>, BuildError> {
        Ok(self.exists()?.negate())
    }
}
