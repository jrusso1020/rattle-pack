//! Nonempty, model-specific expressions for SELECT.
use super::super::association::JoinPart;
use super::super::{
    schema::RangeType, ArrayElement, AssociationKey, Entity, FieldCode, JoinKeys, Jsonb, PgArray,
    PgRange, RangeElement,
};
use super::{
    quoted, verified, BindValue, BuildError, Column, LikePattern, Model, PhantomData, Text,
    MAX_FILTERS,
};

#[derive(Clone, Copy)]
enum Operator {
    Like,
    ILike,
    LowerEqual,
    Equal,
    Greater,
    Less,
    IsNull,
    IsNotNull,
    In,
    AnyId,
    AnyUuid,
    Contains,
    ContainedBy,
    Overlaps,
    Adjacent,
    RangePoint(RangeType),
    HasKey,
    HasAnyKey,
    HasAllKeys,
    JsonPathEqual,
}

#[derive(Clone)]
enum Expression {
    Pairs([(&'static str, bool); 2]),
    Test {
        column: &'static str,
        op: Operator,
        slots: usize,
    },
    Exists {
        schema: &'static str,
        table: &'static str,
        parts: Vec<JoinPart>,
        condition: Option<Box<Self>>,
    },
    And(Box<(Self, Self)>),
    Or(Box<(Self, Self)>),
    Not(Box<Self>),
}

/// An owned, reusable condition. All values are separate bindings.
/// Build leaves on typed columns and attach the result with [super::Select::filter].
#[must_use]
pub struct Predicate<M: Model> {
    expr: Expression,
    pub(super) terms: usize,
    pub(super) bindings: Vec<Vec<u8>>,
    model: PhantomData<M>,
}

// A predicate contains no records, so cloning one never requires M: Clone.
impl<M: Model> Clone for Predicate<M> {
    fn clone(&self) -> Self {
        Self {
            expr: self.expr.clone(),
            terms: self.terms,
            bindings: self.bindings.clone(),
            model: PhantomData,
        }
    }
}

impl<M: Model, T> Column<M, T> {
    fn test(&self, op: Operator, bindings: Vec<Vec<u8>>) -> Predicate<M> {
        Predicate {
            expr: Expression::Test {
                column: self.name,
                op,
                slots: bindings.len(),
            },
            terms: 1,
            bindings,
            model: PhantomData,
        }
    }

    pub fn is_null(&self) -> Predicate<M> {
        self.test(Operator::IsNull, vec![])
    }

    pub fn is_not_null(&self) -> Predicate<M> {
        self.test(Operator::IsNotNull, vec![])
    }
}

impl<M: Model, T: BindValue> Column<M, T> {
    pub fn eq(&self, value: &T) -> Predicate<M> {
        self.test(Operator::Equal, vec![value.to_bind_bytes()])
    }

    pub fn gt(&self, value: &T) -> Predicate<M> {
        self.test(Operator::Greater, vec![value.to_bind_bytes()])
    }

    pub fn lt(&self, value: &T) -> Predicate<M> {
        self.test(Operator::Less, vec![value.to_bind_bytes()])
    }

    pub fn is_in(&self, values: &[T]) -> Result<Predicate<M>, BuildError> {
        if values.is_empty() {
            return Err(BuildError::EmptyFilter);
        }
        if !verified::fits_filter_slots(0, values.len()) {
            return Err(BuildError::TooManyBindings);
        }
        Ok(self.test(
            Operator::In,
            values.iter().map(BindValue::to_bind_bytes).collect(),
        ))
    }
}

// PostgreSQL resolves #> paths and key lists as text[]. Array quoting also
// preserves names such as "NULL", empty strings and embedded commas.
fn json_keys(keys: &[&str]) -> Result<Vec<u8>, FieldCode> {
    let mut budget = 8192_usize;
    for key in keys {
        budget = budget
            .checked_sub(key.len().max(1) + 1)
            .ok_or(FieldCode::TooLong)?;
    }
    let values = keys.iter().map(|key| (*key).to_owned()).collect();
    Ok(PgArray::<String>::from_values(values)?.to_bind_bytes())
}

// Rattle resolves methods by the concrete column type. Share the JSONB
// operations without extending unrelated column types.
macro_rules! json_predicates {
    () => {
        /// PostgreSQL JSONB containment (@>).
        pub fn contains(&self, value: &Jsonb) -> Predicate<M> {
            self.test(Operator::Contains, vec![value.to_bind_bytes()])
        }

        /// PostgreSQL JSONB reverse containment (<@).
        pub fn contained_by(&self, value: &Jsonb) -> Predicate<M> {
            self.test(Operator::ContainedBy, vec![value.to_bind_bytes()])
        }

        /// Test for a top-level object key or string in an array.
        pub fn has_key(&self, key: &str) -> Result<Predicate<M>, FieldCode> {
            super::super::jsonb::check_string(key)?;
            Ok(self.test(Operator::HasKey, vec![key.as_bytes().to_vec()]))
        }

        /// True when any supplied key exists at the top level.
        pub fn has_any_key(&self, keys: &[&str]) -> Result<Predicate<M>, FieldCode> {
            Ok(self.test(Operator::HasAnyKey, vec![json_keys(keys)?]))
        }

        /// True when all supplied keys exist at the top level.
        pub fn has_all_keys(&self, keys: &[&str]) -> Result<Predicate<M>, FieldCode> {
            Ok(self.test(Operator::HasAllKeys, vec![json_keys(keys)?]))
        }

        /// Compare a nested JSONB value. PostgreSQL interprets numeric segments
        /// inside arrays as zero-based indexes. Missing paths do not equal JSON null.
        pub fn path_eq(&self, path: &[&str], value: &Jsonb) -> Result<Predicate<M>, FieldCode> {
            Ok(self.test(
                Operator::JsonPathEqual,
                vec![json_keys(path)?, value.to_bind_bytes()],
            ))
        }
    };
}

impl<M: Model> Column<M, Jsonb> {
    json_predicates!();
}

impl<M: Model, T: super::super::EmbeddedRecord> Column<M, super::super::Embedded<T>> {
    json_predicates!();
}

impl<M: Model, T: RangeElement> Column<M, PgRange<T>> {
    /// PostgreSQL @> tests whether the column contains a point.
    pub fn contains_value(&self, point: &T) -> Predicate<M> {
        self.test(Operator::RangePoint(T::TYPE), vec![point.to_bind_bytes()])
    }

    /// True when the entire supplied range is inside the column.
    pub fn contains(&self, other: &PgRange<T>) -> Predicate<M> {
        self.test(Operator::Contains, vec![other.to_bind_bytes()])
    }

    /// True when the supplied range contains the column.
    pub fn contained_by(&self, other: &PgRange<T>) -> Predicate<M> {
        self.test(Operator::ContainedBy, vec![other.to_bind_bytes()])
    }

    /// True when the ranges share at least one point.
    pub fn overlaps(&self, other: &PgRange<T>) -> Predicate<M> {
        self.test(Operator::Overlaps, vec![other.to_bind_bytes()])
    }

    /// True when the ranges touch without overlapping.
    pub fn adjacent(&self, other: &PgRange<T>) -> Predicate<M> {
        self.test(Operator::Adjacent, vec![other.to_bind_bytes()])
    }
}

impl<M: Model, T: ArrayElement> Column<M, PgArray<T>> {
    /// PostgreSQL @> tests membership of all requested elements, ignoring duplicates.
    pub fn contains(&self, values: &PgArray<T>) -> Predicate<M> {
        self.test(Operator::Contains, vec![values.to_bind_bytes()])
    }

    /// PostgreSQL <@ tests whether the column is contained in the supplied array.
    pub fn contained_by(&self, values: &PgArray<T>) -> Predicate<M> {
        self.test(Operator::ContainedBy, vec![values.to_bind_bytes()])
    }

    /// PostgreSQL && tests whether the arrays have any element in common.
    pub fn overlaps(&self, values: &PgArray<T>) -> Predicate<M> {
        self.test(Operator::Overlaps, vec![values.to_bind_bytes()])
    }
}

fn key_array<K: AssociationKey>(ids: impl Iterator<Item = K>) -> Vec<u8> {
    let mut array = vec![b'{'];
    for (index, id) in ids.enumerate() {
        if index > 0 {
            array.push(b',');
        }
        array.extend(id.to_bind_bytes());
    }
    array.push(b'}');
    array
}

impl<M: Model, K: AssociationKey> Column<M, K> {
    pub(crate) fn any_id(&self, ids: &[K]) -> Predicate<M> {
        self.test(
            if K::UUID {
                Operator::AnyUuid
            } else {
                Operator::AnyId
            },
            vec![key_array(ids.iter().copied())],
        )
    }
}

impl<M: Model> Predicate<M> {
    pub(crate) fn any_pair<A: AssociationKey, B: AssociationKey>(
        first: Column<M, A>,
        second: Column<M, B>,
        keys: &[(A, B)],
    ) -> Self {
        Self {
            expr: Expression::Pairs([(first.name, A::UUID), (second.name, B::UUID)]),
            terms: 1,
            bindings: vec![
                key_array(keys.iter().map(|pair| pair.0)),
                key_array(keys.iter().map(|pair| pair.1)),
            ],
            model: PhantomData,
        }
    }
}

impl<M: Model> Column<M, Text> {
    /// Compare ASCII text using the same C collation as a lowercase index.
    pub fn eq_lower(&self, value: &Text) -> Predicate<M> {
        self.test(Operator::LowerEqual, vec![value.to_bind_bytes()])
    }

    pub fn like(&self, pattern: LikePattern<'_>) -> Result<Predicate<M>, BuildError> {
        Ok(self.test(Operator::Like, vec![pattern.encode()?]))
    }

    pub fn ilike(&self, pattern: LikePattern<'_>) -> Result<Predicate<M>, BuildError> {
        Ok(self.test(Operator::ILike, vec![pattern.encode()?]))
    }
}

impl<M: Model> Predicate<M> {
    pub(crate) fn related<R: Entity>(
        keys: JoinKeys<M, R>,
        condition: Option<Predicate<R>>,
    ) -> Result<Self, BuildError> {
        let target = R::table()?;
        if keys
            .parts
            .iter()
            .any(|part| !target.columns.contains(&part.right))
        {
            return Err(BuildError::UnknownColumn);
        }
        let (condition, terms, bindings) = match condition {
            Some(filter) => {
                filter.check_columns(target.columns)?;
                if filter.terms >= MAX_FILTERS {
                    return Err(BuildError::TooManyFilters);
                }
                (
                    Some(Box::new(filter.expr)),
                    filter.terms + 1,
                    filter.bindings,
                )
            }
            None => (None, 1, Vec::new()),
        };
        Ok(Self {
            expr: Expression::Exists {
                schema: target.schema,
                table: target.name,
                parts: keys.parts,
                condition,
            },
            terms,
            bindings,
            model: PhantomData,
        })
    }

    /// Require both conditions within a single group.
    pub fn and(self, other: Self) -> Result<Self, BuildError> {
        self.combine(other, Expression::And)
    }

    /// Accept either condition within a single group.
    pub fn or(self, other: Self) -> Result<Self, BuildError> {
        self.combine(other, Expression::Or)
    }

    /// SQL NOT preserves unknown results from comparisons with NULL.
    pub fn negate(mut self) -> Self {
        // Collapse consecutive negations so the leaf limit also bounds depth.
        self.expr = match self.expr {
            Expression::Not(inner) => *inner,
            expr => Expression::Not(Box::new(expr)),
        };
        self
    }

    fn combine(
        mut self,
        other: Self,
        join: fn(Box<(Expression, Expression)>) -> Expression,
    ) -> Result<Self, BuildError> {
        if self.terms + other.terms > MAX_FILTERS {
            return Err(BuildError::TooManyFilters);
        }
        if !verified::fits_filter_slots(self.bindings.len(), other.bindings.len()) {
            return Err(BuildError::TooManyBindings);
        }
        self.expr = join(Box::new((self.expr, other.expr)));
        self.terms += other.terms;
        self.bindings.extend(other.bindings);
        Ok(self)
    }

    pub(super) fn check_columns(&self, columns: &[&str]) -> Result<(), BuildError> {
        if self.expr.allowed(columns) {
            Ok(())
        } else {
            Err(BuildError::UnknownColumn)
        }
    }

    pub(super) fn render(
        &self,
        sql: &mut Vec<u8>,
        sqlite: bool,
        number: &mut u8,
        table: &'static str,
    ) {
        self.expr.render(sql, sqlite, number, Scope::Table(table));
    }

    pub(super) fn render_qualified(
        &self,
        sql: &mut Vec<u8>,
        sqlite: bool,
        number: &mut u8,
        prefix: &[u8],
    ) {
        self.expr.render(sql, sqlite, number, Scope::Join(prefix));
    }
}

// The enclosing table needs qualification only inside a subquery. A dot
// in each generated alias prevents collisions with legal model identifiers.
#[derive(Clone, Copy)]
enum Scope<'a> {
    Table(&'static str),
    Join(&'a [u8]),
    Related(usize, &'a [u8]),
}

impl Scope<'_> {
    fn qualify(self, sql: &mut Vec<u8>) {
        match self {
            Self::Table(name) => {
                quoted(sql, name);
                sql.push(b'.');
            }
            Self::Join(prefix) => sql.extend_from_slice(prefix),
            Self::Related(_, alias) => {
                sql.extend_from_slice(alias);
                sql.push(b'.');
            }
        }
    }
}

impl Expression {
    fn allowed(&self, columns: &[&str]) -> bool {
        match self {
            Self::Pairs(parts) => parts.iter().all(|(name, _)| columns.contains(name)),
            Self::Test { column, .. } => columns.contains(column),
            Self::Exists { parts, .. } => parts.iter().all(|part| columns.contains(&part.left)),
            Self::Not(expr) => expr.allowed(columns),
            Self::And(pair) | Self::Or(pair) => pair.0.allowed(columns) && pair.1.allowed(columns),
        }
    }

    fn render(&self, sql: &mut Vec<u8>, sqlite: bool, number: &mut u8, scope: Scope<'_>) {
        match self {
            Self::Exists {
                schema,
                table,
                parts,
                condition,
            } => {
                let depth = match scope {
                    Scope::Related(n, _) => n + 1,
                    _ => 1,
                };
                let alias = format!(r#""pack.{depth}""#);
                let child = Scope::Related(depth, alias.as_bytes());
                sql.extend_from_slice(b"EXISTS (SELECT 1 FROM ");
                quoted(sql, schema);
                sql.push(b'.');
                quoted(sql, table);
                sql.extend_from_slice(b" AS ");
                sql.extend_from_slice(alias.as_bytes());
                sql.extend_from_slice(b" WHERE ");
                for (i, part) in parts.iter().enumerate() {
                    if i > 0 {
                        sql.extend_from_slice(b" AND ");
                    }
                    child.qualify(sql);
                    quoted(sql, part.right);
                    sql.extend_from_slice(b" = ");
                    scope.qualify(sql);
                    quoted(sql, part.left);
                }
                if let Some(condition) = condition {
                    sql.extend_from_slice(b" AND ");
                    condition.render(sql, sqlite, number, child);
                }
                sql.push(b')');
            }
            Self::And(pair) | Self::Or(pair) => {
                sql.push(b'(');
                pair.0.render(sql, sqlite, number, scope);
                sql.extend_from_slice(if matches!(self, Self::And(_)) {
                    b" AND "
                } else {
                    b" OR "
                });
                pair.1.render(sql, sqlite, number, scope);
                sql.push(b')');
            }
            Self::Not(expr) => {
                sql.extend_from_slice(b"NOT (");
                expr.render(sql, sqlite, number, scope);
                sql.push(b')');
            }
            Self::Pairs(columns) => {
                sql.push(b'(');
                for (index, (column, _)) in columns.iter().enumerate() {
                    if index > 0 {
                        sql.extend_from_slice(b", ");
                    }
                    if !matches!(scope, Scope::Table(_)) {
                        scope.qualify(sql);
                    }
                    quoted(sql, column);
                }
                sql.extend_from_slice(b") IN (SELECT * FROM unnest(");
                for (index, (_, uuid)) in columns.iter().enumerate() {
                    if index > 0 {
                        sql.extend_from_slice(b", ");
                    }
                    verified::append_placeholder(sql, sqlite, *number);
                    *number += 1;
                    sql.extend_from_slice(if *uuid { b"::uuid[]" } else { b"::bigint[]" });
                }
                sql.extend_from_slice(b"))");
            }
            Self::Test { column, op, slots } => {
                if matches!(op, Operator::LowerEqual) {
                    sql.extend_from_slice(b"lower(");
                }
                if !matches!(scope, Scope::Table(_)) {
                    scope.qualify(sql);
                }
                quoted(sql, column);
                sql.extend_from_slice(match op {
                    Operator::Like => b" LIKE ",
                    Operator::ILike => b" ILIKE ",
                    Operator::LowerEqual => br#" COLLATE "C") = lower("#,
                    Operator::Equal => b" = ",
                    Operator::IsNull => b" IS NULL",
                    Operator::IsNotNull => b" IS NOT NULL",
                    Operator::Greater => b" > ",
                    Operator::Less => b" < ",
                    Operator::In => b" IN (",
                    Operator::Contains | Operator::RangePoint(_) => b" @> ",
                    Operator::Adjacent => b" -|- ",
                    Operator::ContainedBy => b" <@ ",
                    Operator::Overlaps => b" && ",
                    Operator::HasKey => b" ? ",
                    Operator::HasAnyKey => b" ?| ",
                    Operator::HasAllKeys => b" ?& ",
                    Operator::JsonPathEqual => b" #> ",
                    Operator::AnyId | Operator::AnyUuid => b" = ANY(",
                });
                for slot in 0..*slots {
                    if slot != 0 {
                        sql.extend_from_slice(if matches!(op, Operator::JsonPathEqual) {
                            b"::text[] = "
                        } else {
                            b", "
                        });
                    }
                    verified::append_placeholder(sql, sqlite, *number);
                    *number += 1;
                }
                match op {
                    Operator::LowerEqual => sql.extend_from_slice(br#"::text COLLATE "C")"#),
                    Operator::In => sql.push(b')'),
                    // Without a scalar cast PostgreSQL infers a range on both sides of @>.
                    Operator::RangePoint(element) => sql.extend_from_slice(match element {
                        RangeType::Integer => b"::integer",
                        RangeType::BigInt => b"::bigint",
                        RangeType::Decimal => b"::numeric",
                        RangeType::Date => b"::date",
                        RangeType::LocalTimestamp => b"::timestamp",
                        RangeType::Timestamp => b"::timestamptz",
                    }),
                    Operator::JsonPathEqual => sql.extend_from_slice(b"::jsonb"),
                    Operator::AnyUuid => sql.extend_from_slice(b"::uuid[])"),
                    Operator::AnyId => sql.extend_from_slice(b"::bigint[])"),
                    Operator::Like | Operator::ILike => sql.extend_from_slice(b" ESCAPE '!'"),
                    _ => {}
                }
            }
        }
    }
}
