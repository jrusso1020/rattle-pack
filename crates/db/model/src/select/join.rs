//! Declared association joins, typed field projections and grouped reports.
mod path;
use super::super::{association::JoinPart, fetch_decoded, JoinKeys};
use super::{
    quoted, sealed, verified, BuildError, Column, Dialect, FetchError, FieldCode, Fields, GroupBy,
    Model, Order, Param, PhantomData, Predicate, Projection, RawRows, ReadQuery, Row, RowError,
    Select, Sort, Table, MAX_COLUMNS, MAX_ORDERINGS,
};
pub use path::{JoinedPage, JoinedPageFields, PathFields};

/// A model with a declared table, supplied automatically by model!.
pub trait Entity: Model {
    fn table() -> Result<Table<Self>, BuildError>;
}

/// Both records must be present.
pub enum Inner {}
/// Preserve the left record when the right side has no match.
pub enum Left {}

/// A single association join, also the first step in a longer path.
pub type Join<L, R, K> = JoinPath<Select<L>, R, K>;

/// One selection per binding of a single join.
pub type JoinedFields<L, R, K, A, B> = PathFields<Join<L, R, K>, (A, B)>;

/// A path of declared associations. Each new join appends a pair to the result.
/// Use `inner_join` or `left_join` for the next relation on the last model,
/// or the corresponding `_from_source` method for another relation on the root.
#[must_use]
pub struct JoinPath<P, R: Model, K> {
    previous: P,
    clause: JoinClause<R>,
    from_source: bool,
    orderings: Vec<(&'static str, Sort)>,
    kind: PhantomData<K>,
}

// Pair reads and grouped reports use the same ON conditions, source scope
// and parameter order. Grouping changes only projection and the query tail.
pub(crate) struct JoinClause<R: Model> {
    pub(crate) target: Table<R>,
    parts: Vec<JoinPart>,
    conditions: Vec<Predicate<R>>,
}

impl<R: Model> JoinClause<R> {
    pub(crate) fn check_room<P: path::Path>(
        &self,
        source: &P,
        terms: usize,
        bindings: usize,
    ) -> Result<(), BuildError> {
        let on_terms: usize = self.conditions.iter().map(|p| p.terms).sum();
        let on_bindings: usize = self.conditions.iter().map(|p| p.bindings.len()).sum();
        source.room(on_terms + terms, on_bindings + bindings)
    }

    pub(crate) fn render<L: Model>(
        &self,
        source: &Select<L>,
        outer: bool,
        dialect: Dialect,
        sql: &mut Vec<u8>,
    ) -> (u8, Vec<Vec<u8>>) {
        let mut from = FromSql::new(source, dialect);
        from.append(self, outer, b"l.", b"r.");
        from.finish(source);
        sql.extend_from_slice(&from.sql);
        (from.number, from.values)
    }
}

// Emit all ON bindings in join order before the root WHERE filters.
pub struct FromSql {
    sql: Vec<u8>,
    values: Vec<Vec<u8>>,
    number: u8,
    sqlite: bool,
    mysql: bool,
    error: Option<BuildError>,
}

impl FromSql {
    fn new<L: Model>(source: &Select<L>, dialect: Dialect) -> Self {
        let mut sql = b" FROM ".to_vec();
        table(&mut sql, &source.table);
        sql.extend_from_slice(b" AS l");
        Self {
            sql,
            values: vec![],
            number: 1,
            sqlite: dialect == Dialect::Sqlite,
            mysql: false,
            error: None,
        }
    }

    fn new_mysql<L: Model>(source: &Select<L>) -> Self {
        let mut from = Self::new(source, Dialect::Mysql);
        from.mysql = true;
        from.sql = b" FROM ".to_vec();
        mysql_table(&mut from.sql, &source.table);
        from.sql.extend_from_slice(b" AS l");
        from
    }

    fn append<R: Model>(
        &mut self,
        clause: &JoinClause<R>,
        outer: bool,
        parent: &[u8],
        prefix: &[u8],
    ) {
        let sql = &mut self.sql;
        sql.extend_from_slice(if outer {
            b" LEFT JOIN "
        } else {
            b" INNER JOIN "
        });
        if self.mysql {
            mysql_table(sql, &clause.target);
        } else {
            table(sql, &clause.target);
        }
        sql.extend_from_slice(b" AS ");
        sql.extend_from_slice(&prefix[..prefix.len() - 1]);
        sql.extend_from_slice(b" ON ");
        for (i, part) in clause.parts.iter().enumerate() {
            if i > 0 {
                sql.extend_from_slice(b" AND ");
            }
            sql.extend_from_slice(parent);
            if self.mysql {
                mysql_quoted(sql, part.left);
            } else {
                quoted(sql, part.left);
            }
            sql.extend_from_slice(b" = ");
            sql.extend_from_slice(prefix);
            if self.mysql {
                mysql_quoted(sql, part.right);
            } else {
                quoted(sql, part.right);
            }
        }
        for condition in &clause.conditions {
            sql.extend_from_slice(b" AND ");
            if self.mysql {
                match condition
                    .mysql_qualified(std::str::from_utf8(prefix).expect("generated JOIN alias"))
                {
                    Ok(text) => sql.extend_from_slice(text.as_bytes()),
                    Err(error) => self.error = Some(error),
                }
            } else {
                condition.render_qualified(sql, self.sqlite, &mut self.number, prefix);
            }
            self.values.extend(condition.bindings.iter().cloned());
        }
    }

    fn finish<L: Model>(&mut self, source: &Select<L>) {
        for (index, filter) in source.filters.iter().enumerate() {
            self.sql
                .extend_from_slice(if index == 0 { b" WHERE " } else { b" AND " });
            if self.mysql {
                match filter.mysql_qualified("l.") {
                    Ok(text) => self.sql.extend_from_slice(text.as_bytes()),
                    Err(error) => self.error = Some(error),
                }
            } else {
                filter.render_qualified(&mut self.sql, self.sqlite, &mut self.number, b"l.");
            }
            self.values.extend(filter.bindings.iter().cloned());
        }
    }
}

impl<L: Model, R: Entity> JoinPath<Select<L>, R, Left> {
    /// Group by left fields, preserving groups with no right matches.
    /// Count a right key for zero matches. COUNT(*) includes the unmatched row.
    pub fn group_by<K: Projection<L, Fields>>(
        self,
        keys: K,
    ) -> Result<GroupBy<L, K, R>, BuildError> {
        self.group(keys, true)
    }
}

impl<L: Model, R: Entity> JoinPath<Select<L>, R, Inner> {
    /// Group matching pairs by left fields and calculate over right fields.
    pub fn group_by<K: Projection<L, Fields>>(
        self,
        keys: K,
    ) -> Result<GroupBy<L, K, R>, BuildError> {
        self.group(keys, false)
    }
}

impl<L: Model> Select<L> {
    /// Return one pair for each matching row.
    pub fn inner_join<R: Entity>(
        self,
        relation: impl Into<JoinKeys<L, R>>,
    ) -> Result<Join<L, R, Inner>, BuildError> {
        JoinPath::new(self, relation.into(), false)
    }

    /// Return matching pairs and one (left, None) for each unmatched left record.
    pub fn left_join<R: Entity>(
        self,
        relation: impl Into<JoinKeys<L, R>>,
    ) -> Result<Join<L, R, Left>, BuildError> {
        JoinPath::new(self, relation.into(), false)
    }
}

fn position(columns: &[&str], key: &str) -> Result<usize, BuildError> {
    columns
        .iter()
        .position(|name| *name == key)
        .ok_or(BuildError::UnknownColumn)
}

impl<L: Model, R: Entity, Kind> JoinPath<Select<L>, R, Kind> {
    fn group<K: Projection<L, Fields>>(
        self,
        keys: K,
        outer: bool,
    ) -> Result<GroupBy<L, K, R>, BuildError> {
        if !self.orderings.is_empty() {
            return Err(BuildError::UngroupedOrder);
        }
        GroupBy::new(self.previous, keys, Some((self.clause, outer)))
    }
}

fn check_keys(row: &Row<'_>, uuid: bool, source: usize, target: usize) -> Result<(), RowError> {
    let same = if uuid {
        row.uuid(source)? == row.uuid(target)?
    } else {
        row.id(source)? == row.id(target)?
    };
    if !same {
        return Err(RowError::Invalid {
            column: target,
            code: FieldCode::InvalidValue,
        });
    }
    Ok(())
}

pub(super) fn include_key(names: &mut Vec<&'static str>, key: &'static str) -> usize {
    if let Some(i) = names.iter().position(|name| *name == key) {
        return i;
    }
    names.push(key);
    names.len() - 1
}

pub(super) fn fields(sql: &mut Vec<u8>, prefix: &[u8], columns: &[&str]) {
    for (index, name) in columns.iter().enumerate() {
        if index > 0 {
            sql.extend_from_slice(b", ");
        }
        sql.extend_from_slice(prefix);
        quoted(sql, name);
    }
}

fn table<M: Model>(sql: &mut Vec<u8>, table: &Table<M>) {
    quoted(sql, table.schema);
    sql.push(b'.');
    quoted(sql, table.name);
}

// Match ordinary decoder errors to absolute result column positions.
pub(super) fn offset(error: RowError, start: usize) -> RowError {
    let absolute = |column| start.saturating_add(column);
    match error {
        RowError::FieldCount { .. } => error,
        RowError::Null { column } => RowError::Null {
            column: absolute(column),
        },
        RowError::MissingColumn { column } => RowError::MissingColumn {
            column: absolute(column),
        },
        RowError::Invalid { column, code } => RowError::Invalid {
            column: absolute(column),
            code,
        },
    }
}

fn mysql_quoted(sql: &mut Vec<u8>, name: &str) {
    sql.push(b'`');
    sql.extend_from_slice(name.as_bytes());
    sql.push(b'`');
}
fn mysql_table<M: Model>(sql: &mut Vec<u8>, table: &Table<M>) {
    mysql_quoted(sql, table.schema);
    sql.push(b'.');
    mysql_quoted(sql, table.name);
}
fn mysql_fields(sql: &mut Vec<u8>, prefix: &[u8], columns: &[&str]) {
    for (index, name) in columns.iter().enumerate() {
        if index > 0 {
            sql.extend_from_slice(b", ");
        }
        sql.extend_from_slice(prefix);
        mysql_quoted(sql, name);
    }
}
