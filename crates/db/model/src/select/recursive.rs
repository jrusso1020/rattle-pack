//! PostgreSQL recursive walks over declared self associations.
use super::super::{
    fetch_decoded, AssociationKey, BelongsTo, CompositeBelongsTo, CompositeHasMany, ForeignKey,
    HasMany, HasOne, JoinKeys,
};
use super::{
    join::{fields, include_key},
    projection::Whole,
    quoted, render_order_terms, sealed, verified, BindValue, BuildError, Dialect, Entity,
    FetchError, FieldCode, Fields, Order, Param, Projection, RawRows, ReadQuery, Row, RowError,
    Select, SingleQuery, MAX_COLUMNS, MAX_ORDERINGS,
};

/// One visit in a recursive association read. The supplied root has depth zero.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AtDepth<T> {
    pub depth: u8,
    pub record: T,
}

// The relation fixes both the direction of the join and the type of the
// starting identity. For a belongs-to walk the owner is on the right.
pub trait Step<M: Entity>: Into<JoinKeys<M, M>> {
    type Root;
    const INVERSE: bool;
    fn bindings(root: Self::Root) -> Vec<Vec<u8>>;
}

macro_rules! single {
    ($relation:ident, $inverse:expr) => {
        impl<M: Entity, F: ForeignKey> Step<M> for $relation<M, M, F> {
            type Root = F::Key;
            const INVERSE: bool = $inverse;
            fn bindings(root: Self::Root) -> Vec<Vec<u8>> {
                vec![root.to_bind_bytes()]
            }
        }
    };
}
single!(HasMany, false);
single!(HasOne, false);
single!(BelongsTo, true);

macro_rules! pair {
    ($relation:ident, $inverse:expr) => {
        impl<M: Entity, A: AssociationKey, F: ForeignKey> Step<M> for $relation<M, M, A, F> {
            type Root = (A, F::Key);
            const INVERSE: bool = $inverse;
            fn bindings(root: Self::Root) -> Vec<Vec<u8>> {
                vec![root.0.to_bind_bytes(), root.1.to_bind_bytes()]
            }
        }
    };
}
pair!(CompositeHasMany, false);
pair!(CompositeBelongsTo, true);

/// A breadth-first, cycle-safe PostgreSQL read built by [Select::recursive].
#[must_use]
pub struct Recursive<M: Entity, P = Whole<M>> {
    scope: Select<M>,
    keys: JoinKeys<M, M>,
    identity: Vec<&'static str>,
    root: Vec<Vec<u8>>,
    depth: u8,
    projection: P,
}

impl<M: Entity> Select<M> {
    /// Follow a declared self association from one unique, non-null owner key.
    /// The root is included. Filters apply to every level, including the root.
    /// Orderings apply within a level. The page limit caps the combined result.
    /// A maximum depth of 0 through 63 counts edges from the root.
    pub fn recursive<L: Step<M>>(
        mut self,
        relation: L,
        root: L::Root,
        max_depth: u8,
    ) -> Result<Recursive<M>, BuildError> {
        let declared = M::table()?;
        if (self.table.schema, self.table.name, self.table.columns)
            != (declared.schema, declared.name, declared.columns)
        {
            return Err(BuildError::JoinSource);
        }
        if max_depth > 63 {
            return Err(BuildError::RecursiveDepth);
        }
        let keys = relation.into();
        let mut identity = Vec::new();
        for part in &keys.parts {
            self.check_column(part.left)?;
            self.check_column(part.right)?;
            let (column, nullable) = if L::INVERSE {
                (part.right, part.right_nullable)
            } else {
                (part.left, part.left_nullable)
            };
            if nullable {
                return Err(BuildError::NullKey);
            }
            identity.push(column);
            if !self.orderings.iter().any(|&(name, _)| name == column) {
                self.orderings.push((column, Order::Asc.into()));
            }
        }
        // Depth sorts before any caller-supplied ordering.
        if self.orderings.len() + 1 > MAX_ORDERINGS {
            return Err(BuildError::TooManyOrderings);
        }
        self.check_filter_room(identity.len() + 1, identity.len() + 1)?;
        // A visit at depth d has at least d ancestors ahead of it. Even
        // a long chain cannot contribute deeper rows to this page.
        let depth = max_depth.min((self.max_rows() - 1) as u8);
        let projection = self.table.whole();
        Ok(Recursive {
            scope: self,
            keys,
            identity,
            root: L::bindings(root),
            depth,
            projection,
        })
    }
}

impl<M: Entity> Recursive<M> {
    /// Return only these fields and the depth. Join and sort keys stay internal.
    pub fn select<P: Projection<M, Fields>>(
        self,
        projection: P,
    ) -> Result<Recursive<M, P>, BuildError> {
        self.scope.table.field_names(&projection)?;
        Ok(Recursive {
            scope: self.scope,
            keys: self.keys,
            identity: self.identity,
            root: self.root,
            depth: self.depth,
            projection,
        })
    }
}

impl<M: Entity, P> Recursive<M, P> {
    fn render(&self, names: &[&'static str]) -> (Vec<u8>, Vec<Vec<u8>>) {
        let mut inputs = names.to_vec();
        for part in &self.keys.parts {
            include_key(&mut inputs, part.left);
            include_key(&mut inputs, part.right);
        }
        for &(name, _) in &self.scope.orderings {
            include_key(&mut inputs, name);
        }

        // One filtered source for both arms. Keep SELECT at the wire boundary.
        // Dots in internal column names cannot occur in declared identifiers.
        let mut sql = b"SELECT ".to_vec();
        fields(&mut sql, b"", names);
        sql.extend_from_slice(
            br#", "walk.depth" FROM (WITH RECURSIVE visible AS NOT MATERIALIZED (SELECT "#,
        );
        fields(&mut sql, b"", &inputs);
        let mut number = self.scope.render_source(&mut sql);
        let mut values = self.scope.filter_values();
        sql.extend_from_slice(
            br#"), walk AS (SELECT n.*, 0 AS "walk.depth" FROM visible AS n WHERE "#,
        );
        for (i, name) in self.identity.iter().enumerate() {
            if i > 0 {
                sql.extend_from_slice(b" AND ");
            }
            sql.extend_from_slice(b"n.");
            quoted(&mut sql, name);
            sql.extend_from_slice(b" = ");
            verified::append_placeholder(&mut sql, false, number);
            number += 1;
        }
        values.extend(self.root.iter().cloned());
        sql.extend_from_slice(
            br#" UNION ALL SELECT n.*, w."walk.depth" + 1 FROM walk AS w JOIN visible AS n ON "#,
        );
        for (i, part) in self.keys.parts.iter().enumerate() {
            if i > 0 {
                sql.extend_from_slice(b" AND ");
            }
            sql.extend_from_slice(b"w.");
            quoted(&mut sql, part.left);
            sql.extend_from_slice(b" = n.");
            quoted(&mut sql, part.right);
        }
        sql.extend_from_slice(br#" WHERE w."walk.depth" < "#);
        verified::append_placeholder(&mut sql, false, number);
        values.push(self.depth.to_string().into_bytes());
        sql.extend_from_slice(b") CYCLE ");
        fields(&mut sql, b"", &self.identity);
        sql.extend_from_slice(br#" SET "walk.cycle" USING "walk.path" SELECT * FROM walk"#);
        sql.extend_from_slice(br#" WHERE NOT "walk.cycle") AS result ORDER BY "walk.depth" ASC, "#);
        render_order_terms(&mut sql, &self.scope.orderings);
        sql.extend_from_slice(b" LIMIT ");
        verified::append_placeholder(&mut sql, false, number + 1);
        values.push(Param::Limit(self.scope.limit).to_bytes());
        (sql, values)
    }
}
impl<M: Entity, P: Projection<M, Fields>> sealed::Sealed for Recursive<M, P> {}
impl<M: Entity, P: Projection<M, Fields>> SingleQuery for Recursive<M, P> {}
impl<M: Entity, P: Projection<M, Fields>> ReadQuery for Recursive<M, P> {
    type Output = AtDepth<P::Output>;
    fn run<E, F>(mut self, dialect: Dialect, execute: F) -> Result<Vec<Self::Output>, FetchError<E>>
    where
        F: FnMut(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        if dialect != Dialect::Postgres {
            return Err(BuildError::UnsupportedDialect.into());
        }
        self.scope.with_dialect(dialect);
        let names = self.scope.table.field_names(&self.projection)?;
        let column = names.len();
        if column + 1 > MAX_COLUMNS {
            return Err(BuildError::ColumnCount.into());
        }
        let (sql, values) = self.render(&names);
        let sql = std::str::from_utf8(&sql).expect("recursive query syntax is ASCII");
        fetch_decoded(sql, values, self.scope.max_rows(), execute, |raw| {
            let row = Row::new(raw, column + 1)?;
            let depth = row.i64(column)?;
            if !(0..=i64::from(self.depth)).contains(&depth) {
                return Err(RowError::Invalid {
                    column,
                    code: FieldCode::OutOfRange {
                        min: 0,
                        max: i64::from(self.depth),
                    },
                });
            }
            Ok(AtDepth {
                depth: depth as u8,
                record: self.projection.read(&row, &mut 0, None)?,
            })
        })
    }
}
