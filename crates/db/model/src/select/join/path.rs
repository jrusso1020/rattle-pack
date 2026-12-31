//! Keep a typed prefix for each binding. Only the final SQL layout erases
//! the model types, after all columns and relationship keys are validated.
use super::super::{projection::Whole, LookupLimit, PageLimit};
use super::*;
mod page;
pub use page::{JoinedPage, JoinedPageFields};

/// A join path with typed projections in the same nested order as its records.
#[must_use]
pub struct PathFields<P, S> {
    path: P,
    selection: S,
    slots: Vec<Slot>,
}

// These traits live in a private module. Only a declared join can create a path.
pub trait Mode {
    fn outer() -> bool;
}
impl Mode for Left {
    fn outer() -> bool {
        true
    }
}
impl Mode for Inner {
    fn outer() -> bool {
        false
    }
}

pub trait Match<T>: Mode {
    type Output;
    fn matched(value: Option<T>, column: usize) -> Result<Self::Output, RowError>;
}
impl<T> Match<T> for Left {
    type Output = Option<T>;
    fn matched(value: Option<T>, _: usize) -> Result<Self::Output, RowError> {
        Ok(value)
    }
}
impl<T> Match<T> for Inner {
    type Output = T;
    fn matched(value: Option<T>, column: usize) -> Result<T, RowError> {
        value.ok_or(RowError::Null { column })
    }
}

impl<P: LookupLimit, R: Model, K> LookupLimit for JoinPath<P, R, K> {
    fn lookup_limit(&mut self, limit: PageLimit) {
        self.previous.lookup_limit(limit);
    }
}

impl<P: LookupLimit, S> LookupLimit for PathFields<P, S> {
    fn lookup_limit(&mut self, limit: PageLimit) {
        self.path.lookup_limit(limit);
    }
}

pub trait Path: Sized {
    type Root: Model;
    type Last: Model;
    type Full;
    fn root(&self) -> &Select<Self::Root>;
    fn validate_transport(&self, dialect: Dialect) -> Result<(), BuildError> {
        if dialect == Dialect::Postgres {
            Ok(())
        } else {
            Err(BuildError::UnsupportedDialect)
        }
    }
    fn last(&self) -> &Table<Self::Last>;
    fn full(&self) -> Self::Full;
    fn room(&self, terms: usize, bindings: usize) -> Result<(), BuildError>;
    fn orders(&self) -> usize;
    fn render(&self, from: &mut FromSql, slots: &[Slot]);
}

impl<L: Model> Path for Select<L> {
    type Root = L;
    type Last = L;
    type Full = Whole<L>;
    fn validate_transport(&self, dialect: Dialect) -> Result<(), BuildError> {
        self.validate_transport_for(dialect, false)
    }
    fn root(&self) -> &Select<L> {
        self
    }
    fn last(&self) -> &Table<L> {
        &self.table
    }
    fn full(&self) -> Self::Full {
        self.table.whole()
    }
    fn room(&self, terms: usize, bindings: usize) -> Result<(), BuildError> {
        self.check_filter_room(terms, bindings)
    }
    fn orders(&self) -> usize {
        self.orderings.len()
    }
    fn render(&self, _: &mut FromSql, _: &[Slot]) {}
}

impl<P: Path, R: Entity, K: Mode> Path for JoinPath<P, R, K> {
    type Root = P::Root;
    type Last = R;
    type Full = (P::Full, Whole<R>);
    fn validate_transport(&self, dialect: Dialect) -> Result<(), BuildError> {
        self.previous.validate_transport(dialect)?;
        for condition in &self.clause.conditions {
            condition.validate_transport(dialect)?;
        }
        if dialect != Dialect::Postgres
            && self.orderings.iter().any(|(name, _)| {
                R::field_transport_kind(name) == super::super::super::TransportKind::Binary
            })
        {
            return Err(BuildError::UnsupportedDialect);
        }
        Ok(())
    }
    fn root(&self) -> &Select<P::Root> {
        self.previous.root()
    }
    fn last(&self) -> &Table<R> {
        &self.clause.target
    }
    fn full(&self) -> Self::Full {
        (self.previous.full(), self.last().whole())
    }
    fn room(&self, terms: usize, bindings: usize) -> Result<(), BuildError> {
        self.clause.check_room(&self.previous, terms, bindings)
    }
    fn orders(&self) -> usize {
        self.previous.orders() + self.orderings.len()
    }
    fn render(&self, from: &mut FromSql, slots: &[Slot]) {
        let (last, prior) = slots.split_last().expect("a joined table");
        self.previous.render(from, prior);
        let parent = &prior[last.parent];
        from.append(&self.clause, K::outer(), &parent.prefix, &last.prefix);
    }
}

impl<P: Path, R: Entity, K: Mode> JoinPath<P, R, K> {
    /// Follow a declared association on the last table. Require a match.
    pub fn inner_join<T: Entity>(
        self,
        relation: impl Into<JoinKeys<R, T>>,
    ) -> Result<JoinPath<Self, T, Inner>, BuildError> {
        JoinPath::new(self, relation.into(), false)
    }
    /// Follow a declared association on the last table. Keep unmatched rows.
    pub fn left_join<T: Entity>(
        self,
        relation: impl Into<JoinKeys<R, T>>,
    ) -> Result<JoinPath<Self, T, Left>, BuildError> {
        JoinPath::new(self, relation.into(), false)
    }
    /// Require another match from the original source, independent of earlier joins.
    pub fn inner_join_from_source<T: Entity>(
        self,
        relation: impl Into<JoinKeys<P::Root, T>>,
    ) -> Result<JoinPath<Self, T, Inner>, BuildError> {
        JoinPath::new(self, relation.into(), true)
    }
    /// Join another optional relation on the original source.
    pub fn left_join_from_source<T: Entity>(
        self,
        relation: impl Into<JoinKeys<P::Root, T>>,
    ) -> Result<JoinPath<Self, T, Left>, BuildError> {
        JoinPath::new(self, relation.into(), true)
    }

    pub(super) fn new<M: Model>(
        previous: P,
        keys: JoinKeys<M, R>,
        from_source: bool,
    ) -> Result<Self, BuildError> {
        let columns = if from_source {
            previous.root().table.columns
        } else {
            previous.last().columns
        };
        let target = R::table()?;
        for part in &keys.parts {
            position(columns, part.left)?;
            position(target.columns, part.right)?;
        }
        Ok(Self {
            previous,
            from_source,
            clause: JoinClause {
                target,
                parts: keys.parts,
                conditions: vec![],
            },
            orderings: vec![],
            kind: PhantomData,
        })
    }

    /// Restrict matches for the newest table only.
    pub fn on(&mut self, condition: Predicate<R>) -> Result<&mut Self, BuildError> {
        condition.check_columns(self.last().columns)?;
        self.room(condition.terms, condition.bindings.len())?;
        self.clause.conditions.push(condition);
        Ok(self)
    }

    /// Order by a field on the newest table after all previous orderings.
    pub fn order_by<T>(
        &mut self,
        column: &Column<R, T>,
        direction: Order,
    ) -> Result<&mut Self, BuildError> {
        position(self.last().columns, column.name)?;
        if self.orders() >= MAX_ORDERINGS {
            return Err(BuildError::TooManyOrderings);
        }
        self.orderings.push((column.name, direction.into()));
        Ok(self)
    }

    /// Select one scalar or tuple per binding. Nest earlier bindings to the left,
    /// e.g. `path.select((author_name, book_title), stars)`.
    pub fn select<A, B>(self, prior: A, last: B) -> Result<PathFields<Self, (A, B)>, BuildError>
    where
        Self: Project<(A, B)>,
    {
        PathFields::new(self, (prior, last))
    }
}

// Slot offsets are finalized only after later joins have included all
// required keys. A sibling can add a field to the very first binding.
pub struct Slot {
    binary: bool,
    names: Vec<&'static str>,
    prefix: Vec<u8>,
    orderings: Vec<(&'static str, Sort)>,
    start: usize,
    parent: usize,
    keys: Vec<KeySlot>,
}

struct KeySlot {
    source: usize,
    target: usize,
}

pub trait Project<S>: Path {
    type Output;
    fn layout(&self, fields: &S, slots: &mut Vec<Slot>) -> Result<(), BuildError>;
    fn read(&self, fields: &S, slots: &[Slot], row: &Row<'_>) -> Result<Self::Output, RowError>;
}

impl<L: Model, A: Projection<L, Fields>> Project<A> for Select<L> {
    type Output = A::Output;
    fn layout(&self, fields: &A, slots: &mut Vec<Slot>) -> Result<(), BuildError> {
        let names = self.table.field_names(fields)?;
        let binary = names.iter().any(|name| {
            L::field_transport_kind(name) == super::super::super::TransportKind::Binary
        });
        slots.push(Slot {
            names,
            binary,
            prefix: b"l.".to_vec(),
            orderings: self.orderings.clone(),
            start: 0,
            parent: 0,
            keys: vec![],
        });
        Ok(())
    }
    fn read(&self, fields: &A, _: &[Slot], row: &Row<'_>) -> Result<Self::Output, RowError> {
        fields.read(row, &mut 0, None)
    }
}

impl<P: Project<A>, R: Entity, K: Match<B::Output>, A, B: Projection<R, Fields>> Project<(A, B)>
    for JoinPath<P, R, K>
{
    type Output = (P::Output, K::Output);
    fn layout(&self, fields: &(A, B), slots: &mut Vec<Slot>) -> Result<(), BuildError> {
        self.previous.layout(&fields.0, slots)?;
        let index = slots.len();
        let parent = if self.from_source { 0 } else { index - 1 };
        let mut names = self.last().field_names(&fields.1)?;
        let mut keys = Vec::with_capacity(self.clause.parts.len());
        for part in &self.clause.parts {
            keys.push(KeySlot {
                source: include_key(&mut slots[parent].names, part.left),
                target: include_key(&mut names, part.right),
            });
        }
        let prefix = if index == 1 {
            b"r.".to_vec()
        } else {
            format!("j{index}.").into_bytes()
        };
        let binary = names.iter().any(|name| {
            R::field_transport_kind(name) == super::super::super::TransportKind::Binary
        });
        slots.push(Slot {
            names,
            binary,
            prefix,
            orderings: self.orderings.clone(),
            parent,
            keys,
            start: 0,
        });
        Ok(())
    }
    fn read(
        &self,
        fields: &(A, B),
        slots: &[Slot],
        row: &Row<'_>,
    ) -> Result<Self::Output, RowError> {
        let (slot, prior) = slots.split_last().expect("a joined table");
        let previous = self.previous.read(&fields.0, prior, row)?;
        let parent = &prior[slot.parent];
        let target = slot.start + slot.keys[0].target;
        let raw = &row.fields[slot.start..slot.start + slot.names.len()];
        let empty = raw.iter().all(Option::is_none);
        // A previous outer join can erase a whole binding. Its own decoder
        // has already ruled out a partially missing key.
        let absent = slot.parent != 0
            && row
                .optional(parent.start + parent.keys[0].target)?
                .is_none();
        // Nullable components are absent together, even when a required
        // prefix (such as a tenant ID) remains on a detached child.
        if empty && !absent {
            let mut missing = None;
            let mut present = false;
            for (part, key) in self.clause.parts.iter().zip(&slot.keys) {
                if part.left_nullable {
                    let column = parent.start + key.source;
                    if row.optional(column)?.is_none() {
                        missing = Some(column);
                    } else {
                        present = true;
                    }
                }
            }
            if let Some(column) = missing.filter(|_| present) {
                return Err(RowError::Null { column });
            }
        }
        for (part, key) in self.clause.parts.iter().zip(&slot.keys) {
            let source = parent.start + key.source;
            if !empty {
                check_keys(row, part.uuid, source, slot.start + key.target)?;
            } else if !absent && (!part.left_nullable || row.optional(source)?.is_some()) {
                if part.uuid {
                    row.uuid(source)?;
                } else {
                    row.id(source)?;
                }
            }
        }
        let matched = if empty {
            None
        } else {
            let mut start = slot.start;
            Some(fields.1.read(row, &mut start, None)?)
        };
        Ok((previous, K::matched(matched, target)?))
    }
}

impl<P: Project<S>, S> PathFields<P, S> {
    fn new(path: P, selection: S) -> Result<Self, BuildError> {
        let mut slots = vec![];
        path.layout(&selection, &mut slots)?;
        let mut width = 0;
        for slot in &mut slots {
            slot.start = width;
            width += slot.names.len();
            if width > MAX_COLUMNS {
                return Err(BuildError::ColumnCount);
            }
        }
        Ok(Self {
            path,
            selection,
            slots,
        })
    }
}

impl<P, S> sealed::Sealed for PathFields<P, S> {}
impl<P: Project<S>, S> ReadQuery for PathFields<P, S> {
    type Output = P::Output;
    fn run<E, F>(self, dialect: Dialect, execute: F) -> Result<Vec<Self::Output>, FetchError<E>>
    where
        F: FnMut(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        self.path.validate_transport(dialect)?;
        if dialect == Dialect::Mysql && self.slots.len() > 2 {
            return Err(BuildError::UnsupportedDialect.into());
        }
        if dialect != Dialect::Postgres && self.slots.iter().any(|slot| slot.binary) {
            return Err(BuildError::UnsupportedDialect.into());
        }
        let root = self.path.root();
        let mut sql = b"SELECT ".to_vec();
        let mut width = 0;
        for slot in &self.slots {
            if width != 0 {
                sql.extend_from_slice(b", ");
            }
            if dialect == Dialect::Mysql {
                mysql_fields(&mut sql, &slot.prefix, &slot.names);
            } else {
                fields(&mut sql, &slot.prefix, &slot.names);
            }
            width += slot.names.len();
        }
        let mut from = if dialect == Dialect::Mysql {
            FromSql::new_mysql(root)
        } else {
            FromSql::new(root, dialect)
        };
        self.path.render(&mut from, &self.slots);
        from.finish(root);
        sql.extend_from_slice(&from.sql);
        if let Some(error) = from.error {
            return Err(error.into());
        }
        if dialect == Dialect::Mysql {
            mysql_order(&mut sql, &self.slots)?;
        } else {
            order(&mut sql, &self.slots);
        }
        sql.extend_from_slice(b" LIMIT ");
        if dialect == Dialect::Mysql {
            sql.push(b'?');
        } else {
            verified::append_placeholder(&mut sql, from.sqlite, from.number);
        }
        from.values.push(Param::Limit(root.limit).to_bytes());
        let sql = std::str::from_utf8(&sql).expect("JOIN syntax is ASCII");
        fetch_decoded(sql, from.values, root.max_rows(), execute, |raw| {
            let row = Row::new(raw, width)?;
            self.path.read(&self.selection, &self.slots, &row)
        })
    }
}

impl<P, R: Model, K> sealed::Sealed for JoinPath<P, R, K> {}
impl<P: Path, R: Entity, K: Mode> ReadQuery for JoinPath<P, R, K>
where
    Self: Project<(P::Full, Whole<R>)>,
{
    type Output = <Self as Project<(P::Full, Whole<R>)>>::Output;
    fn run<E, F>(self, dialect: Dialect, execute: F) -> Result<Vec<Self::Output>, FetchError<E>>
    where
        F: FnMut(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        let selection = (self.previous.full(), self.clause.target.whole());
        PathFields::new(self, selection)
            .map_err(FetchError::Build)?
            .run(dialect, execute)
    }
}

fn order(sql: &mut Vec<u8>, slots: &[Slot]) {
    let mut first = true;
    for slot in slots {
        for &(name, direction) in &slot.orderings {
            sql.extend_from_slice(if first { b" ORDER BY " } else { b", " });
            first = false;
            sql.extend_from_slice(&slot.prefix);
            quoted(sql, name);
            direction.render(sql);
        }
    }
}

fn mysql_order(sql: &mut Vec<u8>, slots: &[Slot]) -> Result<(), BuildError> {
    let mut first = true;
    for slot in slots {
        for &(name, sort) in &slot.orderings {
            if sort.bytewise || sort.direction.nulls_first().is_some() {
                return Err(BuildError::UnsupportedDialect);
            }
            sql.extend_from_slice(if first { b" ORDER BY " } else { b", " });
            first = false;
            sql.extend_from_slice(&slot.prefix);
            mysql_quoted(sql, name);
            sql.extend_from_slice(if sort.direction.descending() {
                b" DESC"
            } else {
                b" ASC"
            });
        }
    }
    Ok(())
}
