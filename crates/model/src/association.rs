//! Explicit one-query association loading with key validation at the adapter boundary.

use super::select::MAX_FILTER_BINDINGS;
use super::{verified, BuildError, Column, FetchError, Id, Model, RawRows, Select};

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
    UnexpectedParent { row: usize },
    MissingParent { child: usize },
}

/// Children selected for one requested parent, in the adapter's row order.
pub struct Loaded<C> {
    pub parent: Id,
    pub rows: Vec<C>,
}

/// A parent-to-many-children relationship between two row models.
pub struct HasMany<P: Model, C: Model> {
    parent_key: fn(&P) -> Id,
    child_key: fn(&C) -> Id,
    foreign_column: Column<C, Id>,
}

impl<P: Model, C: Model> HasMany<P, C> {
    pub fn new(
        parent_key: fn(&P) -> Id,
        child_key: fn(&C) -> Id,
        foreign_column: Column<C, Id>,
    ) -> Self {
        Self {
            parent_key,
            child_key,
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
        let mut groups = self.preload_many(std::slice::from_ref(parent), query, execute)?;
        Ok(groups.pop().expect("one group for one parent").rows)
    }

    /// Load one bounded page shared across the requested parents in one query.
    ///
    /// Groups follow parent input order and may be empty. The SELECT's limit
    /// applies across the batch. An empty input does not invoke the adapter.
    pub fn preload_many<E, F>(
        &self,
        parents: &[P],
        mut query: Select<C>,
        execute: F,
    ) -> Result<Vec<Loaded<C>>, PreloadError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        if parents.is_empty() {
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
        for (index, parent) in parents.iter().enumerate() {
            let id = (self.parent_key)(parent);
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
            let key = (self.child_key)(&child);
            let index = verified::parent_index(&keys, key.get())
                .ok_or(PreloadError::UnexpectedChild { row })?;
            groups[index].rows.push(child);
        }
        Ok(groups)
    }
}

/// Each parent row is stored once. The indexed links follow child input order.
pub struct LoadedParents<P> {
    pub parents: Vec<P>,
    pub child_to_parent: Vec<usize>,
}

/// A required child-to-parent relationship between two row models.
pub struct BelongsTo<C: Model, P: Model> {
    child_key: fn(&C) -> Id,
    parent_key: fn(&P) -> Id,
    parent_column: Column<P, Id>,
}

impl<C: Model, P: Model> BelongsTo<C, P> {
    pub fn new(
        child_key: fn(&C) -> Id,
        parent_key: fn(&P) -> Id,
        parent_column: Column<P, Id>,
    ) -> Self {
        Self {
            child_key,
            parent_key,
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
    ) -> Result<LoadedParents<P>, PreloadError<E>>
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
            let id = (self.child_key)(child);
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
            child_slots.push(slot);
        }
        if !verified::within_page(ids.len(), query.max_rows()) {
            return Err(PreloadError::ParentLimitTooSmall {
                required: ids.len(),
                limit: query.max_rows(),
            });
        }
        query
            .where_in(&self.parent_column, &ids)
            .map_err(PreloadError::Build)?;
        let parents = query.fetch(execute).map_err(PreloadError::Fetch)?;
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
            let row = parent_slots[slot].ok_or(PreloadError::MissingParent { child })?;
            child_to_parent.push(row);
        }
        Ok(LoadedParents {
            parents,
            child_to_parent,
        })
    }
}
