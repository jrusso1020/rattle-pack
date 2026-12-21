//! Page the parent set before expanding each bounded child set.
use super::super::super::super::{AssociationKey, CastValue, ForeignKey, HasMany};
use super::super::super::{batch::DecodeKey, CursorKey, PageLimit, WithChildren};
use super::*;

struct Pages<R: Model, I, K: CursorKey<R>> {
    foreign: Column<R, I>,
    limit: PageLimit,
    key: K,
    direction: K::Direction,
    checkpoints: Vec<(I, K::Position)>,
}

/// One PostgreSQL statement returning a page of parents with a page of children each.
#[must_use]
pub struct JoinedPage<L: Model, R: Model, I, K: CursorKey<R>> {
    join: Join<L, R, Left>,
    pages: Pages<R, I, K>,
}

/// A joined page returning only the chosen parent and child fields.
#[must_use]
pub struct JoinedPageFields<L: Model, R: Model, I, K: CursorKey<R>, A, B> {
    fields: JoinedFields<L, R, Left, A, B>,
    pages: Pages<R, I, K>,
    indexes: Vec<usize>,
}

impl<L: Model> Select<L> {
    /// Page a has-many relation with LEFT JOIN LATERAL. Supply an unordered
    /// child scope and a stable key unique within each parent. Both limits
    /// apply independently and their product must fit in 64 rows.
    pub fn join_per_parent<R: Entity, F: ForeignKey, K: CursorKey<R>>(
        self,
        relation: HasMany<L, R, F>,
        mut children: Select<R>,
        key: K,
        direction: K::Direction,
    ) -> Result<JoinedPage<L, R, F::Key, K>, BuildError> {
        let parents = self.max_rows();
        let count = children.max_rows();
        if PageLimit::new(parents * count).is_none() {
            return Err(BuildError::PageBudget {
                parents,
                children: count,
            });
        }
        let foreign = relation.foreign_column;
        let mut join = self.left_join(relation)?;
        let target = join.last();
        if (target.schema, target.name, target.columns)
            != (
                children.table.schema,
                children.table.name,
                children.table.columns,
            )
        {
            return Err(BuildError::JoinSource);
        }
        if join.left_nullable {
            return Err(BuildError::NullKey);
        }
        if !children.orderings.is_empty() {
            return Err(BuildError::CursorOrder);
        }
        key.configure(&mut children, direction, false)?;
        if children
            .orderings
            .iter()
            .any(|(name, _)| *name == foreign.name)
        {
            return Err(BuildError::PreloadOrder);
        }
        let owner = join.previous.table.columns[join.clause.left_key];
        if !join
            .previous
            .orderings
            .iter()
            .any(|(name, _)| *name == owner)
        {
            if join.previous.orderings.len() >= MAX_ORDERINGS {
                return Err(BuildError::TooManyOrderings);
            }
            join.previous.orderings.push((owner, Order::Asc));
        }
        join.previous.with_dialect(Dialect::Postgres);
        join.orderings = children.orderings;
        for filter in children.filters {
            join.on(filter)?;
        }
        // Root filter accounting already reserves its own limit.
        join.room(0, 1)?;
        Ok(JoinedPage {
            join,
            pages: Pages {
                foreign,
                limit: children.limit,
                key,
                direction,
                checkpoints: vec![],
            },
        })
    }
}

impl<L: Model, R: Entity, I: AssociationKey, K: CursorKey<R>> JoinedPage<L, R, I, K> {
    /// Resume only this parent, exclusively. Supply each parent at most once.
    pub fn after(&mut self, parent: I, last: K::Position) -> Result<&mut Self, BuildError> {
        if self.pages.checkpoints.iter().any(|(id, _)| *id == parent) {
            return Err(BuildError::DuplicateCursor);
        }
        let seek = self.pages.key.seek(last, self.pages.direction, false)?;
        let condition = self.pages.foreign.eq(&parent).negate().or(seek)?;
        self.join
            .room(condition.terms, condition.bindings.len() + 1)?;
        self.join.on(condition)?;
        self.pages.checkpoints.push((parent, last));
        Ok(self)
    }

    /// Narrow both sides. Relationship and cursor fields are checked even
    /// when they are absent from the returned projections.
    pub fn select<A: Projection<L, Fields>, B: Projection<R, Fields>>(
        self,
        left: A,
        right: B,
    ) -> Result<JoinedPageFields<L, R, I, K, A, B>, BuildError> {
        let mut fields = self.join.select(left, right)?;
        let mut indexes = vec![];
        let mut width = 0;
        for (i, slot) in fields.slots.iter_mut().enumerate() {
            slot.start = width;
            for &(name, _) in &slot.orderings {
                let column = include_key(&mut slot.names, name);
                if i == 1 {
                    indexes.push(width + column);
                }
            }
            width += slot.names.len();
        }
        if width > MAX_COLUMNS {
            return Err(BuildError::ColumnCount);
        }
        Ok(JoinedPageFields {
            fields,
            pages: self.pages,
            indexes,
        })
    }
}

impl<L: Model, R: Model, I, K: CursorKey<R>> sealed::Sealed for JoinedPage<L, R, I, K> {}
impl<L: Model, R: Entity, I: AssociationKey + CastValue, K: DecodeKey<R>> ReadQuery
    for JoinedPage<L, R, I, K>
{
    type Output = WithChildren<L, R>;
    fn run<E, F>(self, dialect: Dialect, execute: F) -> Result<Vec<Self::Output>, FetchError<E>>
    where
        F: FnMut(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        let left = self.join.previous.table.whole();
        let right = self.join.last().whole();
        self.select(left, right)
            .map_err(FetchError::Build)?
            .run(dialect, execute)
    }
}

impl<L: Model, R: Model, I, K: CursorKey<R>, A, B> sealed::Sealed
    for JoinedPageFields<L, R, I, K, A, B>
{
}
impl<
        L: Model,
        R: Entity,
        I: AssociationKey + CastValue,
        K: DecodeKey<R>,
        A: Projection<L, Fields>,
        B: Projection<R, Fields>,
    > ReadQuery for JoinedPageFields<L, R, I, K, A, B>
{
    type Output = WithChildren<A::Output, B::Output>;
    fn run<E, F>(self, dialect: Dialect, execute: F) -> Result<Vec<Self::Output>, FetchError<E>>
    where
        F: FnMut(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        if dialect != Dialect::Postgres {
            return Err(FetchError::Build(BuildError::UnsupportedDialect));
        }
        let join = &self.fields.path;
        let slots = &self.fields.slots;
        let child = &slots[1];
        let width = child.start + child.names.len();
        let root = join.previous.max_rows();
        let limit = self.pages.limit.get();
        let (sql, values) = render(join, slots, self.pages.limit);
        let rows = fetch_decoded(&sql, values, root * limit, execute, |raw| {
            let row = Row::new(raw, width)?;
            let (record, right) = join.read(&self.fields.selection, slots, &row)?;
            let column = child.parent_key;
            let parent = I::decode_bytes(row.required(column)?)
                .map_err(|code| RowError::Invalid { column, code })?;
            let matched = match right {
                Some(value) => Some((self.pages.key.decode_key(&row, &self.indexes)?, value)),
                None => None,
            };
            Ok((parent, raw[..child.start].to_vec(), record, matched))
        })?;
        let mut result: Vec<Self::Output> = vec![];
        let mut seen = vec![];
        let mut previous = vec![];
        let mut last = None;
        for (row, (parent, left, record, matched)) in rows.into_iter().enumerate() {
            let invalid = FetchError::InvalidCursor { row };
            if seen.last() != Some(&parent) {
                if seen.contains(&parent) || seen.len() >= usize::from(root) {
                    return Err(invalid);
                }
                seen.push(parent);
                previous = left;
                last = self
                    .pages
                    .checkpoints
                    .iter()
                    .find(|(id, _)| *id == parent)
                    .map(|(_, pos)| *pos);
                result.push(WithChildren {
                    record,
                    children: vec![],
                });
            } else if left != previous
                || matched.is_none()
                || result.last().unwrap().children.is_empty()
            {
                return Err(invalid);
            }
            if let Some((point, value)) = matched {
                let group = result.last_mut().unwrap();
                if group.children.len() >= usize::from(limit)
                    || last.is_some_and(|p| !K::compare(p, point, self.pages.direction).is_lt())
                {
                    return Err(invalid);
                }
                group.children.push(value);
                last = Some(point);
            }
        }
        Ok(result)
    }
}

fn render<L: Model, R: Entity>(
    join: &Join<L, R, Left>,
    slots: &[Slot],
    limit: PageLimit,
) -> (String, Vec<Vec<u8>>) {
    let left = &slots[0];
    let right = &slots[1];
    let mut sql = b"SELECT ".to_vec();
    fields(&mut sql, b"l.", &left.names);
    sql.extend_from_slice(b", ");
    fields(&mut sql, b"r.", &right.names);
    sql.extend_from_slice(b" FROM (SELECT ");
    fields(&mut sql, b"", &left.names);
    join.previous.render_page(&mut sql);
    let mut values = join.previous.bind_values();
    let mut number = values.len() as u8 + 1;

    sql.extend_from_slice(b") AS l LEFT JOIN LATERAL (SELECT ");
    fields(&mut sql, b"r.", &right.names);
    sql.extend_from_slice(b" FROM ");
    table(&mut sql, join.last());
    sql.extend_from_slice(b" AS r WHERE r.");
    quoted(&mut sql, right.names[right.key]);
    sql.extend_from_slice(b" = l.");
    quoted(&mut sql, left.names[right.parent_key]);
    for condition in &join.clause.conditions {
        sql.extend_from_slice(b" AND ");
        condition.render_qualified(&mut sql, false, &mut number, b"r.");
        values.extend(condition.bindings.iter().cloned());
    }
    order(&mut sql, &slots[1..]);
    sql.extend_from_slice(b" LIMIT ");
    verified::append_placeholder(&mut sql, false, number);
    values.push(Param::Limit(limit).to_bytes());
    sql.extend_from_slice(b") AS r ON TRUE");
    order(&mut sql, slots);
    (
        String::from_utf8(sql).expect("JOIN syntax is ASCII"),
        values,
    )
}
