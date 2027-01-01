//! A typed chain of bounded child queries. Each level loads the whole frontier.
use super::super::key::TupleKey;
use super::super::{
    association::MAX_CHILDREN, AssociationKey, BelongsTo, Entity, ForeignKey, HasMany, HasOne,
    KeyedBelongsTo, KeyedHasMany, PageLimit,
};
use super::{
    fetch_rows, sealed, verified, BuildError, Column, Dialect, FetchError, Id, Model,
    OptionalQuery, Order, RawRows, ReadQuery, Select,
};
use std::sync::Arc;

/// One record and its matching children in the child query's order.
/// For a nested selection, each child carries its own loaded relationship.
#[derive(Debug, PartialEq, Eq)]
pub struct WithChildren<P, C> {
    pub record: P,
    pub children: Vec<C>,
}

/// One record with its matching has-one child, if present.
#[derive(Debug, PartialEq, Eq)]
pub struct WithChild<M, C> {
    pub record: M,
    pub child: Option<C>,
}

/// A child with a shared parent. A nullable belongs-to lookup gives an optional
/// Arc. An inverse always has a parent because the child matched its owner.
#[derive(Debug, PartialEq, Eq)]
pub struct WithParent<M, P> {
    pub record: M,
    pub parent: P,
}

/// Built by Select::preload. Run with all or optional on a database or session.
#[must_use]
pub struct Preload<M: Model, Path> {
    query: Select<M>,
    path: Path,
    // Set only when this selection is embedded as a child.
    per_parent: bool,
}

/// A has-many preload with an optional nested path.
pub type PreloadMany<P, C, K = Id, N = ()> = Preload<P, (HasMany<P, C, K>, Preload<C, N>)>;

type CollectionPlan<M, R, C, N> = Preload<M, (R, Preload<C, N>)>;

/// Collection links that can partition a ranked preload by their owner.
pub trait Collection {
    fn owner_column(&self, name: &str) -> bool;
}
impl<M: Model, C: Model, K: ForeignKey> Collection for HasMany<M, C, K> {
    fn owner_column(&self, name: &str) -> bool {
        self.foreign_column.name == name
    }
}
impl<M: Entity, C: Entity, K: TupleKey<M, C>> Collection for KeyedHasMany<M, C, K> {
    fn owner_column(&self, name: &str) -> bool {
        self.foreign_columns().as_ref().contains(&name)
    }
}

impl<M: Model> From<Select<M>> for Preload<M, ()> {
    fn from(query: Select<M>) -> Self {
        Self {
            query,
            path: (),
            per_parent: false,
        }
    }
}

impl<M: Model> Select<M> {
    /// Load a declared association. The related selection can preload another.
    /// Has-many shares a page. Singular relations derive a cap from distinct keys.
    pub fn preload<C: Model, R, N>(
        self,
        relation: R,
        children: impl Into<Preload<C, N>>,
    ) -> Preload<M, (R, Preload<C, N>)>
    where
        (R, Preload<C, N>): Attach<M>,
    {
        Preload {
            query: self,
            path: (relation, children.into()),
            per_parent: false,
        }
    }

    /// Load up to the child selection's limit for each parent on PostgreSQL, SQLite and MySQL.
    /// Append a non-null ID unique within that parent to break ordering ties.
    /// The actual parent count times the child limit must fit in 64 rows.
    pub fn preload_per_parent<C: Model, R: Collection, N: Attach<C>>(
        self,
        relation: R,
        children: impl Into<Preload<C, N>>,
        key: Column<C, impl AssociationKey>,
        order: Order,
    ) -> Result<CollectionPlan<M, R, C, N>, BuildError>
    where
        (R, Preload<C, N>): Attach<M>,
    {
        let mut children = children.into();
        if key.nullable
            || relation.owner_column(key.name)
            || children
                .query
                .orderings
                .iter()
                .any(|&(name, _)| name == key.name)
        {
            return Err(BuildError::PreloadOrder);
        }
        children.query.order_by(&key, order)?;
        children.per_parent = true;
        Ok(self.preload(relation, children))
    }

    // With room for a sentinel, N + 1 rows suffice to expose a duplicate.
    // At capacity, put the largest key group first so even a duplicate at
    // the end of the user's ordering is visible inside the wire limit.
    pub(crate) fn fetch_singular<E, F>(
        mut self,
        keys: &[&str],
        count: usize,
        execute: F,
    ) -> Result<Vec<M>, FetchError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        if let Some(limit) = PageLimit::new(count as u16 + 1) {
            self.with_limit(limit);
            return self.fetch(execute);
        }
        self.with_limit(PageLimit::new(count as u16).expect("bounded parent page"));
        let mut sql = b"SELECT ".to_vec();
        self.render_columns(&mut sql);
        let slot = self.render_source(&mut sql);
        sql.extend_from_slice(b" ORDER BY COUNT(*) OVER (PARTITION BY ");
        super::join::fields(&mut sql, b"", keys);
        sql.extend_from_slice(b") DESC, ");
        super::join::fields(&mut sql, b"", keys);
        sql.extend_from_slice(b" LIMIT ");
        verified::append_placeholder(&mut sql, false, slot);
        let sql = std::str::from_utf8(&sql).expect("SELECT uses ASCII syntax");
        fetch_rows(sql, self.bind_values(), self.max_rows(), execute)
    }

    pub(crate) fn fetch_ranked<E, F>(
        &self,
        foreign_keys: &[&str],
        total: u16,
        execute: F,
    ) -> Result<Vec<M>, FetchError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        if self.dialect() == Dialect::Mysql {
            return self.fetch_ranked_mysql(foreign_keys, total, execute);
        }
        // The dot in the quoted rank alias is outside the model identifier grammar.
        let mut sql = b"SELECT ".to_vec();
        self.render_columns(&mut sql);
        sql.extend_from_slice(b" FROM (SELECT ");
        self.render_columns(&mut sql);
        sql.extend_from_slice(b", ROW_NUMBER() OVER (PARTITION BY ");
        super::join::fields(&mut sql, b"", foreign_keys);
        self.render_order(&mut sql);
        sql.extend_from_slice(br#") AS "pack.rank""#);
        let slot = self.render_source(&mut sql);
        sql.extend_from_slice(br#") AS ranked WHERE "pack.rank" <= "#);
        if self.dialect() == Dialect::Sqlite {
            sql.extend_from_slice(b"CAST(");
        }
        verified::append_placeholder(&mut sql, self.dialect() == Dialect::Sqlite, slot);
        if self.dialect() == Dialect::Sqlite {
            sql.extend_from_slice(b" AS INTEGER)");
        }
        sql.extend_from_slice(b" ORDER BY ");
        super::join::fields(&mut sql, b"", foreign_keys);
        sql.extend_from_slice(br#", "pack.rank""#);
        let sql = std::str::from_utf8(&sql).expect("SELECT uses ASCII syntax");
        fetch_rows(sql, self.bind_values(), total, execute)
    }

    fn fetch_ranked_mysql<E, F>(
        &self,
        foreign_keys: &[&str],
        total: u16,
        execute: F,
    ) -> Result<Vec<M>, FetchError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        self.validate_transport(true)?;
        if foreign_keys.len() != 1
            || !self.table.columns.contains(&foreign_keys[0])
            || self.orderings.is_empty()
        {
            return Err(BuildError::UnsupportedDialect.into());
        }
        let columns = self
            .table
            .columns
            .iter()
            .map(|name| format!("`{name}`"))
            .collect::<Vec<_>>()
            .join(", ");
        let mut order = Vec::new();
        for (name, sort) in &self.orderings {
            if sort.bytewise || sort.direction.nulls_first().is_some() {
                return Err(BuildError::UnsupportedDialect.into());
            }
            order.push(format!(
                "`{name}` {}",
                if sort.direction.descending() {
                    "DESC"
                } else {
                    "ASC"
                }
            ));
        }
        let key = foreign_keys[0];
        let mut sql=format!("SELECT {columns} FROM (SELECT {columns}, ROW_NUMBER() OVER (PARTITION BY `{key}` ORDER BY {}) AS `pack.rank` FROM `{}`.`{}`",order.join(", "),self.table.schema,self.table.name);
        for (index, filter) in self.filters.iter().enumerate() {
            sql.push_str(if index == 0 { " WHERE " } else { " AND " });
            sql.push_str(&filter.mysql_sql()?);
        }
        sql.push_str(&format!(
            ") AS ranked WHERE `pack.rank` <= CAST(? AS UNSIGNED) ORDER BY `{key}`, `pack.rank`"
        ));
        if sql.len() > 8192 {
            return Err(BuildError::UnsupportedDialect.into());
        }
        let values = self.bind_values();
        if values.len() > 16 {
            return Err(BuildError::TooManyBindings.into());
        }
        fetch_rows(&sql, values, total, execute)
    }
}

/// Multiple relationships for one record. Destructure related in call order.
#[derive(Debug, PartialEq, Eq)]
pub struct WithRelations<M, T> {
    pub record: M,
    pub related: T,
}

/// Two branches of a preload plan, both rooted at the same records.
pub struct Siblings<A, B>(A, B);

type Together<M, A, R, C, N> = Preload<M, Siblings<A, (R, Preload<C, N>)>>;

// A plain Select converts to Preload<M, ()> as a leaf. Only an existing
// relationship can be paired with a sibling.
pub trait Nonempty {}
impl<R, C: Model, N> Nonempty for (R, Preload<C, N>) {}
impl<A, B> Nonempty for Siblings<A, B> {}

impl<M: Model, A: Attach<M> + Nonempty> Preload<M, A> {
    /// Load another association on the same records in a separate query.
    pub fn preload<C: Model, R, N>(
        self,
        relation: R,
        selection: impl Into<Preload<C, N>>,
    ) -> Together<M, A, R, C, N>
    where
        (R, Preload<C, N>): Attach<M>,
    {
        Preload {
            query: self.query,
            path: Siblings(self.path, (relation, selection.into())),
            per_parent: self.per_parent,
        }
    }

    /// Load another has-many relationship with a separate limit for each parent.
    pub fn preload_per_parent<C: Model, R: Collection, N: Attach<C>>(
        self,
        relation: R,
        children: impl Into<Preload<C, N>>,
        key: Column<C, impl AssociationKey>,
        order: Order,
    ) -> Result<Together<M, A, R, C, N>, BuildError>
    where
        (R, Preload<C, N>): Attach<M>,
    {
        let ranked = self
            .query
            .preload_per_parent(relation, children, key, order)?;
        Ok(Preload {
            query: ranked.query,
            path: Siblings(self.path, ranked.path),
            per_parent: self.per_parent,
        })
    }
}

// A path loads one slot per borrowed record, preserving input order.
// Only after every branch succeeds do we move the records into the output.
pub trait Attach<M: Model>: Sized {
    fn validate_transport(&self, dialect: Dialect) -> Result<(), BuildError> {
        if dialect == Dialect::Postgres {
            Ok(())
        } else {
            Err(BuildError::UnsupportedDialect)
        }
    }
    type Output;
    type Slot;
    fn width() -> usize {
        1
    }

    fn finish(record: M, slot: Self::Slot) -> Self::Output;

    fn load<E, F>(
        self,
        records: &[M],
        depth: usize,
        dialect: Dialect,
        execute: &mut F,
    ) -> Result<Vec<Self::Slot>, FetchError<E>>
    where
        F: FnMut(&str, &[&[u8]], usize) -> Result<RawRows, E>;

    fn attach<E, F>(
        self,
        records: Vec<M>,
        depth: usize,
        dialect: Dialect,
        execute: &mut F,
    ) -> Result<Vec<Self::Output>, FetchError<E>>
    where
        F: FnMut(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        if records.is_empty() {
            return Ok(Vec::new());
        }
        let slots = self.load(&records, depth, dialect, execute)?;
        Ok(records
            .into_iter()
            .zip(slots)
            .map(|(record, slot)| Self::finish(record, slot))
            .collect())
    }
}

impl<M: Model> Attach<M> for () {
    type Output = M;
    type Slot = ();
    fn validate_transport(&self, _: Dialect) -> Result<(), BuildError> {
        Ok(())
    }

    // Leaf records need neither a new output vector nor a traversal.
    fn attach<E, F>(
        self,
        records: Vec<M>,
        _: usize,
        _: Dialect,
        _: &mut F,
    ) -> Result<Vec<M>, FetchError<E>>
    where
        F: FnMut(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        Ok(records)
    }

    fn finish(record: M, _: ()) -> M {
        record
    }
    fn load<E, F>(
        self,
        records: &[M],
        _: usize,
        _: Dialect,
        _: &mut F,
    ) -> Result<Vec<()>, FetchError<E>>
    where
        F: FnMut(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        Ok(vec![(); records.len()])
    }
}

impl<M: Model, A: Attach<M>, B: Attach<M>> Attach<M> for Siblings<A, B> {
    type Output = WithRelations<M, Self::Slot>;
    type Slot = (A::Slot, B::Slot);
    fn validate_transport(&self, dialect: Dialect) -> Result<(), BuildError> {
        self.0.validate_transport(dialect)?;
        self.1.validate_transport(dialect)
    }
    fn width() -> usize {
        A::width() + 1
    }

    fn finish(record: M, related: Self::Slot) -> Self::Output {
        WithRelations { record, related }
    }

    fn load<E, F>(
        self,
        records: &[M],
        depth: usize,
        dialect: Dialect,
        execute: &mut F,
    ) -> Result<Vec<Self::Slot>, FetchError<E>>
    where
        F: FnMut(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        let index = A::width();
        let branch = |index, error| FetchError::PreloadBranch {
            depth,
            index,
            error: Box::new(error),
        };
        // Appending a sibling nests the previous branches on the left.
        // They have already assigned their own indices when there is more than one.
        let left = self
            .0
            .load(records, depth, dialect, execute)
            .map_err(|error| if index == 1 { branch(0, error) } else { error })?;
        let right = self
            .1
            .load(records, depth, dialect, execute)
            .map_err(|error| branch(index, error))?;
        Ok(left.into_iter().zip(right).collect())
    }
}

/// A forward preload that shares each owner with its matching children.
pub struct Inverse<A>(A);

impl<M: Model, A: Forward<M>> Preload<M, A> {
    /// Share the immediate owner with each matching child without a reverse query.
    /// Call once after adding all has-one and has-many siblings at this level.
    /// Each child becomes a WithParent holding the same Arc as the group record.
    /// Nested selections can opt in independently.
    pub fn with_inverse(self) -> Preload<M, Inverse<A>> {
        Preload {
            query: self.query,
            path: Inverse(self.path),
            per_parent: self.per_parent,
        }
    }
}

// Restrict linking to forward paths. An optional belongs-to lookup also
// produces an Option slot, but it refers to a different owner.
pub trait Forward<M: Model>: Attach<M> {
    type Linked;
    type Group;
    fn link(owner: &Arc<M>, slot: Self::Slot) -> Self::Linked;
    fn group(record: Arc<M>, linked: Self::Linked) -> Self::Group;
}

impl<M: Model, A: Forward<M>> Attach<M> for Inverse<A> {
    type Output = A::Group;
    type Slot = A::Slot;
    fn validate_transport(&self, dialect: Dialect) -> Result<(), BuildError> {
        self.0.validate_transport(dialect)
    }

    fn finish(record: M, slot: Self::Slot) -> Self::Output {
        // Only the bare record is shared. It cannot retain the group.
        let owner = Arc::new(record);
        let linked = A::link(&owner, slot);
        A::group(owner, linked)
    }

    fn load<E, F>(
        self,
        records: &[M],
        depth: usize,
        dialect: Dialect,
        execute: &mut F,
    ) -> Result<Vec<Self::Slot>, FetchError<E>>
    where
        F: FnMut(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        self.0.load(records, depth, dialect, execute)
    }
}

impl<M: Model, A: Forward<M>, B: Forward<M>> Forward<M> for Siblings<A, B> {
    type Linked = (A::Linked, B::Linked);
    type Group = WithRelations<Arc<M>, Self::Linked>;

    fn link(owner: &Arc<M>, (left, right): Self::Slot) -> Self::Linked {
        (A::link(owner, left), B::link(owner, right))
    }

    fn group(record: Arc<M>, related: Self::Linked) -> Self::Group {
        WithRelations { record, related }
    }
}

impl<M: Model, C: Model, K: ForeignKey, N: Attach<C>> Forward<M>
    for (HasOne<M, C, K>, Preload<C, N>)
{
    type Linked = Option<WithParent<N::Output, Arc<M>>>;
    type Group = WithChild<Arc<M>, WithParent<N::Output, Arc<M>>>;

    fn link(owner: &Arc<M>, slot: Self::Slot) -> Self::Linked {
        slot.map(|record| WithParent {
            record,
            parent: Arc::clone(owner),
        })
    }

    fn group(record: Arc<M>, child: Self::Linked) -> Self::Group {
        WithChild { record, child }
    }
}

macro_rules! collection_path {
    ($relation:ty, $model:ident, $($k:ident : $bound:path),+) => {
        impl<M: $model, C: $model, $($k: $bound),+, N: Attach<C>> Forward<M>
            for ($relation, Preload<C, N>)
        {
            type Linked = Vec<WithParent<N::Output, Arc<M>>>;
            type Group = WithChildren<Arc<M>, WithParent<N::Output, Arc<M>>>;

            fn link(owner: &Arc<M>, slot: Self::Slot) -> Self::Linked {
                slot.into_iter()
                    .map(|record| WithParent { record, parent: Arc::clone(owner) })
                    .collect()
            }

            fn group(record: Arc<M>, children: Self::Linked) -> Self::Group {
                WithChildren { record, children }
            }
        }

        impl<M: $model, C: $model, $($k: $bound),+, N: Attach<C>> Attach<M>
            for ($relation, Preload<C, N>)
        {
            type Output = WithChildren<M, N::Output>;
            type Slot = Vec<N::Output>;
            fn validate_transport(&self, dialect: Dialect) -> Result<(), BuildError> { self.1.validate_transport(dialect) }
            fn finish(record: M, children: Self::Slot) -> Self::Output {
                WithChildren { record, children }
            }

            fn load<E, F>(
                self,
                records: &[M],
                depth: usize,
                dialect: Dialect,
                execute: &mut F,
            ) -> Result<Vec<Self::Slot>, FetchError<E>>
            where
                F: FnMut(&str, &[&[u8]], usize) -> Result<RawRows, E>,
            {
                let (relation, mut children) = self;
                children.query.with_dialect(dialect);
                let groups = relation
                    .preload_page(records, children.query, children.per_parent, &mut *execute)
                    .map_err(|error| FetchError::Preload {
                        depth,
                        error: Box::new(error),
                    })?;

                // Load descendants once for all the groups, then restore their boundaries.
                let mut lengths = Vec::with_capacity(groups.len());
                let mut rows = Vec::new();
                for group in groups {
                    lengths.push(group.rows.len());
                    rows.extend(group.rows);
                }
                let mut loaded = children
                    .path
                    .attach(rows, depth + 1, dialect, execute)?
                    .into_iter();
                Ok(lengths
                    .into_iter()
                    .map(|length| loaded.by_ref().take(length).collect())
                    .collect())
            }
        }
    };
}
collection_path!(HasMany<M, C, K>, Model, K: ForeignKey);
collection_path!(KeyedHasMany<M, C, K>, Entity, K: TupleKey<M, C>);

impl<M: Model, C: Model, K: ForeignKey, N: Attach<C>> Attach<M>
    for (HasOne<M, C, K>, Preload<C, N>)
{
    type Output = WithChild<M, N::Output>;
    type Slot = Option<N::Output>;
    fn validate_transport(&self, dialect: Dialect) -> Result<(), BuildError> {
        self.1.validate_transport(dialect)
    }
    fn finish(record: M, child: Self::Slot) -> Self::Output {
        WithChild { record, child }
    }

    fn load<E, F>(
        self,
        records: &[M],
        depth: usize,
        dialect: Dialect,
        execute: &mut F,
    ) -> Result<Vec<Self::Slot>, FetchError<E>>
    where
        F: FnMut(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        let (relation, mut children) = self;
        children.query.with_dialect(dialect);
        let slots = relation
            .preload_page(records, children.query, &mut *execute)
            .map_err(|error| FetchError::Preload {
                depth,
                error: Box::new(error),
            })?;
        let present: Vec<_> = slots.iter().map(Option::is_some).collect();
        let rows = slots.into_iter().flatten().collect();
        let mut loaded = children
            .path
            .attach(rows, depth + 1, dialect, execute)?
            .into_iter();
        Ok(present
            .into_iter()
            .map(|found| if found { loaded.next() } else { None })
            .collect())
    }
}

// The association loader validates each link before we traverse descendants.
pub trait Resolve<T>: ForeignKey {
    type Output;
    fn resolve(link: Self::Link, parents: &[Arc<T>]) -> Self::Output;
}

impl<T, K: AssociationKey> Resolve<T> for K {
    type Output = Arc<T>;
    fn resolve(index: usize, parents: &[Arc<T>]) -> Self::Output {
        Arc::clone(&parents[index])
    }
}

impl<T, K: AssociationKey> Resolve<T> for Option<K> {
    type Output = Option<Arc<T>>;
    fn resolve(link: Option<usize>, parents: &[Arc<T>]) -> Self::Output {
        link.map(|index| K::resolve(index, parents))
    }
}

impl<M: Model, P: Model, K: ForeignKey, N: Attach<P>> Attach<M>
    for (BelongsTo<M, P, K>, Preload<P, N>)
where
    K: Resolve<N::Output>,
{
    type Output = WithParent<M, K::Output>;
    type Slot = K::Output;
    fn validate_transport(&self, dialect: Dialect) -> Result<(), BuildError> {
        self.1.validate_transport(dialect)
    }
    fn finish(record: M, parent: Self::Slot) -> Self::Output {
        WithParent { record, parent }
    }

    fn load<E, F>(
        self,
        records: &[M],
        depth: usize,
        dialect: Dialect,
        execute: &mut F,
    ) -> Result<Vec<Self::Slot>, FetchError<E>>
    where
        F: FnMut(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        let (relation, mut parents) = self;
        parents.query.with_dialect(dialect);
        let links = relation
            .preload_page(records, parents.query, &mut *execute)
            .map_err(|error| FetchError::Preload {
                depth,
                error: Box::new(error),
            })?;
        let loaded = parents
            .path
            .attach(links.parents, depth + 1, dialect, execute)?;
        let shared: Vec<_> = loaded.into_iter().map(Arc::new).collect();
        Ok(links
            .child_to_parent
            .into_iter()
            .map(|link| K::resolve(link, &shared))
            .collect())
    }
}

impl<M: Entity, P: Entity, K: TupleKey<P, M>, N: Attach<P>> Attach<M>
    for (KeyedBelongsTo<M, P, K>, Preload<P, N>)
where
    K::Last: Resolve<N::Output>,
{
    type Output = WithParent<M, <K::Last as Resolve<N::Output>>::Output>;
    type Slot = <K::Last as Resolve<N::Output>>::Output;
    fn validate_transport(&self, dialect: Dialect) -> Result<(), BuildError> {
        self.1.validate_transport(dialect)
    }
    fn finish(record: M, parent: Self::Slot) -> Self::Output {
        WithParent { record, parent }
    }

    fn load<E, F>(
        self,
        records: &[M],
        depth: usize,
        dialect: Dialect,
        execute: &mut F,
    ) -> Result<Vec<Self::Slot>, FetchError<E>>
    where
        F: FnMut(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        let (relation, mut parents) = self;
        // Nested inverse reads derive their limit from the distinct child keys.
        parents
            .query
            .with_dialect(dialect)
            .with_limit(PageLimit::new(MAX_CHILDREN as u16).unwrap());
        let links = relation
            .preload_many(records, parents.query, &mut *execute)
            .map_err(|error| FetchError::Preload {
                depth,
                error: Box::new(error),
            })?;
        let rows = parents
            .path
            .attach(links.parents, depth + 1, dialect, execute)?;
        let shared: Vec<_> = rows.into_iter().map(Arc::new).collect();
        Ok(links
            .child_to_parent
            .into_iter()
            .map(|i| K::Last::resolve(i, &shared))
            .collect())
    }
}

impl<M: Model, N: Attach<M>> Preload<M, N> {
    fn validate_transport(&self, dialect: Dialect) -> Result<(), BuildError> {
        self.query.validate_transport_for(dialect, true)?;
        self.path.validate_transport(dialect)
    }
}
impl<M: Model, N: Attach<M>> OptionalQuery for Preload<M, N> {
    fn run_optional<E, F>(
        self,
        dialect: Dialect,
        mut execute: F,
    ) -> Result<Option<Self::Output>, FetchError<E>>
    where
        F: FnMut(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        self.validate_transport(dialect)?;
        let Some(record) = self.query.run_optional(dialect, &mut execute)? else {
            return Ok(None);
        };
        // Attach preserves the number and order of parent records.
        Ok(self
            .path
            .attach(vec![record], 1, dialect, &mut execute)?
            .pop())
    }
}

impl<M: Model, N: Attach<M>> sealed::Sealed for Preload<M, N> {}
impl<M: Model, N: Attach<M>> ReadQuery for Preload<M, N> {
    type Output = N::Output;
    fn run<E, F>(self, dialect: Dialect, mut execute: F) -> Result<Vec<Self::Output>, FetchError<E>>
    where
        F: FnMut(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        self.validate_transport(dialect)?;
        let records = self.query.run(dialect, &mut execute)?;
        self.path.attach(records, 1, dialect, &mut execute)
    }
}
