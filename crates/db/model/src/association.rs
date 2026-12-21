//! Explicit one-query association loading with key validation at the adapter boundary.

use super::select::MAX_FILTER_BINDINGS;
use super::{verified, BuildError, Column, FetchError, Id, Model, PageLimit, RawRows, Select};

const MAX_CHILDREN: usize = 64;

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
    UnexpectedParent { row: usize },
    MissingParent { child: usize },
}

/// Children selected for one requested parent, in the adapter's row order.
pub struct Loaded<C> {
    pub parent: Id,
    pub rows: Vec<C>,
}

/// Required foreign keys link to a row index. Optional keys can also be absent.
/// A present key must resolve to an actual row in either case.
pub trait ForeignKey: Copy + Into<Option<Id>> {
    type Link;
    /// Convert an already resolved index, or the absence of a foreign key.
    fn link(index: Option<usize>) -> Option<Self::Link>;
}

impl ForeignKey for Id {
    type Link = usize;

    fn link(index: Option<usize>) -> Option<Self::Link> {
        index
    }
}

impl ForeignKey for Option<Id> {
    type Link = Option<usize>;

    fn link(index: Option<usize>) -> Option<Self::Link> {
        Some(index)
    }
}

/// A parent-to-many-children relationship between two row models.
pub struct HasMany<P: Model, C: Model, K: ForeignKey = Id> {
    parent_key: fn(&P) -> Id,
    child_key: fn(&C) -> K,
    parent_column: Column<P, Id>,
    foreign_column: Column<C, Id>,
}

impl<P: Model, C: Model, K: ForeignKey> HasMany<P, C, K> {
    pub fn new(
        parent_key: fn(&P) -> Id,
        child_key: fn(&C) -> K,
        parent_column: Column<P, Id>,
        foreign_column: Column<C, Id>,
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
        id: Id,
        query: Select<C>,
        execute: F,
    ) -> Result<Vec<C>, PreloadError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        let mut groups = self.preload_keys(std::iter::once(id), query, execute)?;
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
    ) -> Result<Vec<Loaded<C>>, PreloadError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        self.preload_keys(parents.iter().map(self.parent_key), query, execute)
    }

    fn preload_keys<E, F>(
        &self,
        parents: impl ExactSizeIterator<Item = Id>,
        mut query: Select<C>,
        execute: F,
    ) -> Result<Vec<Loaded<C>>, PreloadError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        if parents.len() == 0 {
            return Ok(Vec::new());
        }
        if parents.len() > MAX_FILTER_BINDINGS {
            return Err(PreloadError::TooManyParents {
                max: MAX_FILTER_BINDINGS,
            });
        }
        let mut ids = Vec::with_capacity(parents.len());
        let mut keys = Vec::with_capacity(parents.len());
        let mut groups = Vec::with_capacity(parents.len());
        for (index, id) in parents.enumerate() {
            if verified::parent_index(&keys, id.get()).is_some() {
                return Err(PreloadError::DuplicateRequestedParent { index });
            }
            ids.push(id);
            keys.push(id.get());
            groups.push(Loaded {
                parent: id,
                rows: Vec::new(),
            });
        }
        query
            .where_in(&self.foreign_column, &ids)
            .map_err(PreloadError::Build)?;
        let children = query.fetch(execute).map_err(PreloadError::Fetch)?;
        for (row, child) in children.into_iter().enumerate() {
            let key = (self.child_key)(&child)
                .into()
                .ok_or(PreloadError::UnexpectedChild { row })?;
            let index = verified::parent_index(&keys, key.get())
                .ok_or(PreloadError::UnexpectedChild { row })?;
            groups[index].rows.push(child);
        }
        Ok(groups)
    }
}

/// A zero-or-one child per parent. Back this relationship with a UNIQUE key.
pub struct HasOne<P: Model, C: Model, K: ForeignKey = Id>(HasMany<P, C, K>);

impl<P: Model, C: Model, K: ForeignKey> HasOne<P, C, K> {
    pub fn new(
        parent_key: fn(&P) -> Id,
        child_key: fn(&C) -> K,
        parent_column: Column<P, Id>,
        foreign_column: Column<C, Id>,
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
        let groups = self.0.preload_many(parents, query, execute)?;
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
    parent_key: fn(&P) -> Id,
    foreign_column: Column<C, Id>,
    parent_column: Column<P, Id>,
}

impl<C: Model, P: Model, K: ForeignKey> BelongsTo<C, P, K> {
    pub fn new(
        child_key: fn(&C) -> K,
        parent_key: fn(&P) -> Id,
        foreign_column: Column<C, Id>,
        parent_column: Column<P, Id>,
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
        mut query: Select<P>,
        execute: F,
    ) -> Result<LoadedParents<P, K::Link>, PreloadError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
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
            let slot = if let Some(existing) = verified::parent_index(&keys, id.get()) {
                existing
            } else {
                if keys.len() == MAX_FILTER_BINDINGS {
                    return Err(PreloadError::TooManyParents {
                        max: MAX_FILTER_BINDINGS,
                    });
                }
                let slot = keys.len();
                ids.push(id);
                keys.push(id.get());
                slot
            };
            child_slots.push(Some(slot));
        }
        if !verified::within_page(ids.len(), query.max_rows()) {
            return Err(PreloadError::ParentLimitTooSmall {
                required: ids.len(),
                limit: query.max_rows(),
            });
        }
        let parents = if ids.is_empty() {
            Vec::new()
        } else {
            query
                .where_in(&self.parent_column, &ids)
                .map_err(PreloadError::Build)?;
            query.fetch(execute).map_err(PreloadError::Fetch)?
        };
        let mut parent_slots = vec![None; keys.len()];
        for (row, parent) in parents.iter().enumerate() {
            let id = (self.parent_key)(parent);
            let slot = verified::parent_index(&keys, id.get())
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

/// A many-to-many read through an explicit model with two required keys.
pub struct Through<P: Model, J: Model, T: Model> {
    links: HasMany<P, J>,
    targets: BelongsTo<J, T>,
}

impl<P: Model, J: Model> HasMany<P, J> {
    /// Follow this relationship through the join model's target association.
    pub fn through<T: Model>(self, targets: BelongsTo<J, T>) -> Through<P, J, T> {
        Through {
            links: self,
            targets,
        }
    }
}

/// Targets are shared across parents. Indexes remain private and validated.
pub struct LoadedThrough<T> {
    targets: Vec<T>,
    groups: Vec<Loaded<usize>>,
}

impl<T> LoadedThrough<T> {
    /// Distinct target rows in the target query's order.
    pub fn targets(&self) -> &[T] {
        &self.targets
    }

    /// First occurrence of each target in link order for a requested parent.
    /// An empty group is distinct from a parent outside the batch.
    pub fn get(&self, parent: Id) -> Option<Vec<&T>> {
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

impl<P: Model, J: Model, T: Model> Through<P, J, T> {
    /// At most one bounded query for links and one for distinct targets.
    /// Filter and order the shared link page. Every target must resolve.
    pub fn preload_many<E, F>(
        &self,
        parents: &[P],
        links: Select<J>,
        targets: Select<T>,
        mut execute: F,
    ) -> Result<LoadedThrough<T>, PreloadError<E>>
    where
        F: FnMut(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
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

/// The two database keys of a declared association, in traversal order.
/// Constructed only from a has-many, has-one or belongs-to relationship.
pub struct JoinKeys<L: Model, R: Model> {
    pub(super) left: Column<L, Id>,
    pub(super) right: Column<R, Id>,
}

impl<P: Model, C: Model, K: ForeignKey> From<HasMany<P, C, K>> for JoinKeys<P, C> {
    fn from(relation: HasMany<P, C, K>) -> Self {
        Self {
            left: relation.parent_column,
            right: relation.foreign_column,
        }
    }
}

impl<P: Model, C: Model, K: ForeignKey> From<HasOne<P, C, K>> for JoinKeys<P, C> {
    fn from(relation: HasOne<P, C, K>) -> Self {
        relation.0.into()
    }
}

impl<C: Model, P: Model, K: ForeignKey> From<BelongsTo<C, P, K>> for JoinKeys<C, P> {
    fn from(relation: BelongsTo<C, P, K>) -> Self {
        Self {
            left: relation.foreign_column,
            right: relation.parent_column,
        }
    }
}
