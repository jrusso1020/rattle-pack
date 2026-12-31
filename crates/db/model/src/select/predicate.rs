//! Nonempty, model-specific expressions for SELECT.
use super::super::association::JoinPart;
use super::super::{
    schema::RangeType, ArrayElement, AssociationKey, Entity, FieldCode, JoinKeys, Jsonb, PgArray,
    PgRange, RangeElement,
};
use super::{
    quoted, verified, BindValue, BuildError, Column, LikePattern, Model, PhantomData, Select, Sort,
    Text, MAX_FILTERS,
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

#[derive(Clone, Copy)]
enum Comparison {
    In,
    Equal,
    Greater,
    Less,
}

#[derive(Clone)]
enum Output {
    Exists(Vec<JoinPart>),
    Compare {
        outer: &'static str,
        op: Comparison,
        inner: &'static str,
        orderings: Vec<(&'static str, Sort)>,
    },
}

#[derive(Clone)]
enum Expression {
    False,
    Cursor {
        column: &'static str,
        comparison: std::cmp::Ordering,
        bytewise: bool,
        null_matches: Option<bool>,
    },
    Tuples(Vec<(&'static str, bool)>),
    Test {
        column: &'static str,
        op: Operator,
        slots: usize,
    },
    Outer {
        inner: &'static str,
        comparison: &'static [u8],
        outer: &'static str,
    },
    Subquery {
        schema: &'static str,
        table: &'static str,
        output: Box<Output>,
        filters: Vec<Self>,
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
    pub(super) transport_bindings: Vec<super::super::TransportValue>,
    pub(super) binary_columns: bool,
    model: PhantomData<M>,
}

// A predicate contains no records, so cloning one never requires M: Clone.
impl<M: Model> Clone for Predicate<M> {
    fn clone(&self) -> Self {
        Self {
            expr: self.expr.clone(),
            terms: self.terms,
            bindings: self.bindings.clone(),
            transport_bindings: self.transport_bindings.clone(),
            binary_columns: self.binary_columns,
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
            transport_bindings: bindings
                .iter()
                .map(|v| super::super::TransportValue::Text(Some(v.clone())))
                .collect(),
            binary_columns: self.transport_kind == super::super::TransportKind::Binary,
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

/// A condition on an inner table and its immediate outer record.
/// Close it with [Self::exists] before using it as a filter.
#[must_use]
pub struct Correlation<I: Entity, O: Model> {
    condition: Predicate<I>,
    outer: PhantomData<O>,
}

impl<I: Entity, O: Model> From<Predicate<I>> for Correlation<I, O> {
    fn from(condition: Predicate<I>) -> Self {
        Self {
            condition,
            outer: PhantomData,
        }
    }
}

impl<I: Entity, O: Model> Correlation<I, O> {
    /// Require another comparison or a local condition on the same inner row.
    pub fn and(self, other: impl Into<Self>) -> Result<Self, BuildError> {
        Ok(self.condition.and(other.into().condition)?.into())
    }

    /// Accept either condition on the same inner row.
    pub fn or(self, other: impl Into<Self>) -> Result<Self, BuildError> {
        Ok(self.condition.or(other.into().condition)?.into())
    }

    /// Negate the inner condition. To exclude matching rows, negate after exists.
    pub fn negate(self) -> Self {
        self.condition.negate().into()
    }

    /// Test whether at least one inner row satisfies the condition.
    pub fn exists(self) -> Result<Predicate<O>, BuildError> {
        Predicate::subquery(Vec::new(), Some(self.condition))
    }
}

impl<I: Entity, T: BindValue> Column<I, T> {
    fn compare_outer<O: Model>(
        &self,
        comparison: &'static [u8],
        outer: Column<O, T>,
    ) -> Correlation<I, O> {
        Predicate {
            expr: Expression::Outer {
                inner: self.name,
                comparison,
                outer: outer.name,
            },
            terms: 1,
            bindings: Vec::new(),
            transport_bindings: Vec::new(),
            binary_columns: self.transport_kind == super::super::TransportKind::Binary
                || outer.transport_kind == super::super::TransportKind::Binary,
            model: PhantomData,
        }
        .into()
    }

    /// Compare this inner column with an equal value on the outer row.
    pub fn eq_outer<O: Model>(&self, outer: Column<O, T>) -> Correlation<I, O> {
        self.compare_outer(b" = ", outer)
    }

    /// Require this inner column to be greater than the outer column.
    pub fn gt_outer<O: Model>(&self, outer: Column<O, T>) -> Correlation<I, O> {
        self.compare_outer(b" > ", outer)
    }

    /// Require this inner column to be less than the outer column.
    pub fn lt_outer<O: Model>(&self, outer: Column<O, T>) -> Correlation<I, O> {
        self.compare_outer(b" < ", outer)
    }
}

/// An inner page scoped to a particular outer model. Build with
/// [Select::correlate] or pass a plain Select for an independent page.
#[must_use]
pub struct Subquery<I: Model, O: Model> {
    page: Select<I>,
    outer: PhantomData<O>,
}

impl<I: Model, O: Model> From<Select<I>> for Subquery<I, O> {
    fn from(page: Select<I>) -> Self {
        Self {
            page,
            outer: PhantomData,
        }
    }
}

impl<I: Entity> Select<I> {
    /// Restrict this page using the enclosing row before ordering and limiting.
    pub fn correlate<O: Model>(
        mut self,
        condition: Correlation<I, O>,
    ) -> Result<Subquery<I, O>, BuildError> {
        self.filter(condition.condition)?;
        Ok(self.into())
    }
}

impl<M: Model, T: BindValue> Column<M, T> {
    fn typed_test(&self, op: Operator, values: &[T]) -> Predicate<M> {
        let mut predicate = self.test(op, values.iter().map(BindValue::to_bind_bytes).collect());
        predicate.transport_bindings = values.iter().map(BindValue::to_transport_value).collect();
        predicate
    }

    /// Test membership in a one-column page. SQL NULL semantics apply.
    pub fn in_query<I: Model>(
        &self,
        query: impl Into<Subquery<I, M>>,
        field: Column<I, T>,
    ) -> Result<Predicate<M>, BuildError> {
        self.compare_query(query.into().page, field, Comparison::In)
    }

    /// Compare for equality with a scalar page limited to one row.
    pub fn eq_query<I: Model>(
        &self,
        query: impl Into<Subquery<I, M>>,
        field: Column<I, T>,
    ) -> Result<Predicate<M>, BuildError> {
        self.compare_query(query.into().page, field, Comparison::Equal)
    }

    /// Require a value greater than the result of a one-row page.
    pub fn gt_query<I: Model>(
        &self,
        query: impl Into<Subquery<I, M>>,
        field: Column<I, T>,
    ) -> Result<Predicate<M>, BuildError> {
        self.compare_query(query.into().page, field, Comparison::Greater)
    }

    /// Require a value less than the result of a one-row page.
    pub fn lt_query<I: Model>(
        &self,
        query: impl Into<Subquery<I, M>>,
        field: Column<I, T>,
    ) -> Result<Predicate<M>, BuildError> {
        self.compare_query(query.into().page, field, Comparison::Less)
    }

    fn compare_query<I: Model>(
        &self,
        page: Select<I>,
        field: Column<I, T>,
        op: Comparison,
    ) -> Result<Predicate<M>, BuildError> {
        page.check_column(field.name)?;
        if !matches!(op, Comparison::In) && page.max_rows() != 1 {
            return Err(BuildError::ScalarLimit);
        }
        // The inner LIMIT uses a slot in the outer filter budget.
        page.check_filter_room(1, 1)?;
        let mut nested_transport = page
            .filters
            .iter()
            .flat_map(|p| p.transport_bindings.clone())
            .collect::<Vec<_>>();
        nested_transport.push(super::super::Param::Limit(page.limit).to_transport_value());
        let nested_binary = self.transport_kind == super::super::TransportKind::Binary
            || field.transport_kind == super::super::TransportKind::Binary
            || page.filters.iter().any(|p| {
                p.binary_columns
                    || p.transport_bindings
                        .iter()
                        .any(|v| v.kind() == super::super::TransportKind::Binary)
            })
            || page.orderings.iter().any(|(name, _)| {
                I::field_transport_kind(name) == super::super::TransportKind::Binary
            });
        let bindings = page.bind_values();
        let terms = 1 + page
            .filters
            .iter()
            .map(|filter| filter.terms)
            .sum::<usize>();
        Ok(Predicate {
            expr: Expression::Subquery {
                schema: page.table.schema,
                table: page.table.name,
                output: Box::new(Output::Compare {
                    outer: self.name,
                    op,
                    inner: field.name,
                    orderings: page.orderings,
                }),
                filters: page.filters.into_iter().map(|filter| filter.expr).collect(),
            },
            terms,
            transport_bindings: nested_transport,
            binary_columns: nested_binary,
            bindings,
            model: PhantomData,
        })
    }

    pub(super) fn cursor_test(
        &self,
        value: &T,
        comparison: std::cmp::Ordering,
        bytewise: bool,
        null_matches: Option<bool>,
    ) -> Predicate<M> {
        Predicate {
            expr: Expression::Cursor {
                column: self.name,
                comparison,
                bytewise,
                null_matches,
            },
            terms: 1,
            bindings: vec![value.to_bind_bytes()],
            transport_bindings: vec![value.to_transport_value()],
            binary_columns: self.transport_kind == super::super::TransportKind::Binary,
            model: PhantomData,
        }
    }

    pub fn eq(&self, value: &T) -> Predicate<M> {
        self.typed_test(Operator::Equal, std::slice::from_ref(value))
    }

    pub fn gt(&self, value: &T) -> Predicate<M> {
        self.typed_test(Operator::Greater, std::slice::from_ref(value))
    }

    pub fn lt(&self, value: &T) -> Predicate<M> {
        self.typed_test(Operator::Less, std::slice::from_ref(value))
    }

    pub fn is_in(&self, values: &[T]) -> Result<Predicate<M>, BuildError> {
        if values.is_empty() {
            return Err(BuildError::EmptyFilter);
        }
        if !verified::fits_filter_slots(0, values.len()) {
            return Err(BuildError::TooManyBindings);
        }
        Ok(self.typed_test(Operator::In, values))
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

    pub(crate) fn key_array(
        self,
        values: impl Iterator<Item = K>,
    ) -> ((&'static str, bool), Vec<u8>) {
        ((self.name, K::UUID), key_array(values))
    }
}

impl<M: Model> Predicate<M> {
    pub fn transport_values(&self) -> &[super::super::TransportValue] {
        &self.transport_bindings
    }
    pub(super) fn validate_transport(&self, dialect: super::Dialect) -> Result<(), BuildError> {
        if dialect != super::Dialect::Postgres
            && (self.binary_columns
                || self
                    .transport_bindings
                    .iter()
                    .any(|v| v.kind() == super::super::TransportKind::Binary))
        {
            return Err(BuildError::UnsupportedDialect);
        }
        let lowered: Result<Vec<_>, _> = self
            .transport_bindings
            .iter()
            .cloned()
            .map(|v| v.into_text(super::super::TextEncoding::PostgresBinaryHex))
            .collect();
        let lowered = lowered.map_err(|_| BuildError::InvalidBinding)?;
        if lowered.len() != self.bindings.len()
            || lowered
                .iter()
                .zip(&self.bindings)
                .any(|(v, old)| v.as_ref() != Some(old))
        {
            return Err(BuildError::InvalidBinding);
        }
        Ok(())
    }

    pub(crate) fn any_tuple<const N: usize>(parts: [((&'static str, bool), Vec<u8>); N]) -> Self {
        let (columns, bindings): (Vec<_>, Vec<Vec<u8>>) = parts.into_iter().unzip();
        Self {
            expr: Expression::Tuples(columns),
            terms: 1,
            transport_bindings: bindings
                .iter()
                .map(|v| super::super::TransportValue::Text(Some(v.clone())))
                .collect(),
            binary_columns: false,
            bindings,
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
        Self::subquery(keys.parts, condition)
    }

    fn subquery<R: Entity>(
        parts: Vec<JoinPart>,
        condition: Option<Predicate<R>>,
    ) -> Result<Self, BuildError> {
        let target = R::table()?;
        if parts
            .iter()
            .any(|part| !target.columns.contains(&part.right))
        {
            return Err(BuildError::UnknownColumn);
        }
        let nested_transport = condition
            .as_ref()
            .map(|p| p.transport_bindings.clone())
            .unwrap_or_default();
        let nested_binary = condition.as_ref().is_some_and(|p| {
            p.binary_columns
                || p.transport_bindings
                    .iter()
                    .any(|v| v.kind() == super::super::TransportKind::Binary)
        });
        let (filters, terms, bindings) = match condition {
            Some(filter) => {
                filter.check_columns(target.columns)?;
                if filter.terms >= MAX_FILTERS {
                    return Err(BuildError::TooManyFilters);
                }
                (vec![filter.expr], filter.terms + 1, filter.bindings)
            }
            None => (Vec::new(), 1, Vec::new()),
        };
        Ok(Self {
            expr: Expression::Subquery {
                schema: target.schema,
                table: target.name,
                output: Box::new(Output::Exists(parts)),
                filters,
            },
            terms,
            transport_bindings: nested_transport,
            binary_columns: nested_binary,
            bindings,
            model: PhantomData,
        })
    }

    pub(super) fn never() -> Self {
        Self {
            expr: Expression::False,
            terms: 1,
            bindings: vec![],
            transport_bindings: vec![],
            binary_columns: false,
            model: PhantomData,
        }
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
        self.transport_bindings.extend(other.transport_bindings);
        self.binary_columns |= other.binary_columns;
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
    Related(usize, &'a [u8], &'a Scope<'a>),
}

impl Scope<'_> {
    fn qualify(self, sql: &mut Vec<u8>) {
        match self {
            Self::Table(name) => {
                quoted(sql, name);
                sql.push(b'.');
            }
            Self::Join(prefix) => sql.extend_from_slice(prefix),
            Self::Related(_, alias, _) => {
                sql.extend_from_slice(alias);
                sql.push(b'.');
            }
        }
    }
}

impl Expression {
    fn allowed(&self, columns: &[&str]) -> bool {
        match self {
            Self::Tuples(parts) => parts.iter().all(|(name, _)| columns.contains(name)),
            Self::False => true,
            Self::Test { column, .. } | Self::Cursor { column, .. } => columns.contains(column),
            Self::Outer { inner, .. } => columns.contains(inner),
            Self::Subquery {
                output, filters, ..
            } => {
                let visible = match output.as_ref() {
                    Output::Exists(parts) => parts.iter().all(|part| columns.contains(&part.left)),
                    Output::Compare { outer, .. } => columns.contains(outer),
                };
                visible && filters.iter().all(|expr| expr.outer_allowed(columns))
            }
            Self::Not(expr) => expr.allowed(columns),
            Self::And(pair) | Self::Or(pair) => pair.0.allowed(columns) && pair.1.allowed(columns),
        }
    }

    // Stop at each nested query. Its outer references were checked against
    // the immediate enclosing table when that subquery was constructed.
    fn outer_allowed(&self, columns: &[&str]) -> bool {
        match self {
            Self::Outer { outer, .. } => columns.contains(outer),
            Self::Not(expr) => expr.outer_allowed(columns),
            Self::And(pair) | Self::Or(pair) => {
                pair.0.outer_allowed(columns) && pair.1.outer_allowed(columns)
            }
            Self::False
            | Self::Cursor { .. }
            | Self::Test { .. }
            | Self::Tuples(_)
            | Self::Subquery { .. } => true,
        }
    }

    fn render(&self, sql: &mut Vec<u8>, sqlite: bool, number: &mut u8, scope: Scope<'_>) {
        match self {
            Self::False => sql.extend_from_slice(b"FALSE"),
            Self::Cursor {
                column,
                comparison,
                bytewise,
                null_matches,
            } => {
                use std::cmp::Ordering;
                if null_matches.is_some() {
                    sql.push(b'(');
                }
                if !matches!(scope, Scope::Table(_)) {
                    scope.qualify(sql);
                }
                quoted(sql, column);
                if *bytewise {
                    sql.extend_from_slice(br#" COLLATE "C""#);
                }
                sql.extend_from_slice(match comparison {
                    Ordering::Less => b" < ",
                    Ordering::Equal => b" = ",
                    Ordering::Greater => b" > ",
                });
                verified::append_placeholder(sql, sqlite, *number);
                *number += 1;
                // Inclusive bounds negate the entire seek. Never leave UNKNOWN
                // in a nullable comparison, even on an equality prefix.
                if let Some(include) = null_matches {
                    sql.extend_from_slice(if *include {
                        b") IS NOT FALSE"
                    } else {
                        b") IS TRUE"
                    });
                }
            }
            Self::Outer {
                inner,
                comparison,
                outer,
            } => {
                let Scope::Related(_, _, parent) = scope else {
                    unreachable!("correlations are only rendered inside subqueries")
                };
                scope.qualify(sql);
                quoted(sql, inner);
                sql.extend_from_slice(comparison);
                parent.qualify(sql);
                quoted(sql, outer);
            }
            Self::Subquery {
                schema,
                table,
                output,
                filters,
            } => {
                let depth = match scope {
                    Scope::Related(n, _, _) => n + 1,
                    _ => 1,
                };
                let alias = format!(r#""pack.{depth}""#);
                let child = Scope::Related(depth, alias.as_bytes(), &scope);
                let parts: &[JoinPart] = match output.as_ref() {
                    Output::Exists(parts) => {
                        sql.extend_from_slice(b"EXISTS (SELECT 1");
                        parts
                    }
                    Output::Compare {
                        outer, op, inner, ..
                    } => {
                        scope.qualify(sql);
                        quoted(sql, outer);
                        sql.extend_from_slice(match op {
                            Comparison::In => b" IN (SELECT ",
                            Comparison::Equal => b" = (SELECT ",
                            Comparison::Greater => b" > (SELECT ",
                            Comparison::Less => b" < (SELECT ",
                        });
                        child.qualify(sql);
                        quoted(sql, inner);
                        &[]
                    }
                };
                sql.extend_from_slice(b" FROM ");
                quoted(sql, schema);
                sql.push(b'.');
                quoted(sql, table);
                sql.extend_from_slice(b" AS ");
                sql.extend_from_slice(alias.as_bytes());
                if !parts.is_empty() || !filters.is_empty() {
                    sql.extend_from_slice(b" WHERE ");
                }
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
                for (i, condition) in filters.iter().enumerate() {
                    if i > 0 || !parts.is_empty() {
                        sql.extend_from_slice(b" AND ");
                    }
                    condition.render(sql, sqlite, number, child);
                }
                if let Output::Compare { orderings, .. } = output.as_ref() {
                    super::render_orderings(sql, orderings);
                    sql.extend_from_slice(b" LIMIT ");
                    verified::append_placeholder(sql, sqlite, *number);
                    *number += 1;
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
            Self::Tuples(columns) => {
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

impl<M: Model> Predicate<M> {
    // Explicit portable scalar subset; all other operators fail before execution.
    pub(super) fn mysql_sql(&self) -> Result<String, BuildError> {
        self.expr.mysql_sql()
    }
}
impl Expression {
    fn mysql_sql(&self) -> Result<String, BuildError> {
        match self {
            Self::Cursor {
                column,
                comparison,
                bytewise: false,
                null_matches: None,
            } => Ok(format!(
                "`{column}` {} ?",
                match comparison {
                    std::cmp::Ordering::Less => "<",
                    std::cmp::Ordering::Equal => "=",
                    std::cmp::Ordering::Greater => ">",
                }
            )),
            Self::Test {
                column,
                op: Operator::IsNull,
                slots: 0,
            } => Ok(format!("`{column}` IS NULL")),
            Self::Test {
                column,
                op: Operator::IsNotNull,
                slots: 0,
            } => Ok(format!("`{column}` IS NOT NULL")),
            Self::False => Ok(String::from("FALSE")),
            Self::Test {
                column,
                op: Operator::In,
                slots,
            } if *slots > 0 && *slots <= 16 => {
                Ok(format!("`{column}` IN ({})", vec!["?"; *slots].join(", ")))
            }
            Self::Test {
                column,
                op,
                slots: 1,
            } => {
                let token = match op {
                    Operator::Equal => "=",
                    Operator::Greater => ">",
                    Operator::Less => "<",
                    _ => return Err(BuildError::UnsupportedDialect),
                };
                Ok(format!("`{column}` {token} ?"))
            }
            Self::And(pair) | Self::Or(pair) => Ok(format!(
                "({} {} {})",
                pair.0.mysql_sql()?,
                if matches!(self, Self::And(_)) {
                    "AND"
                } else {
                    "OR"
                },
                pair.1.mysql_sql()?
            )),
            _ => Err(BuildError::UnsupportedDialect),
        }
    }
}

impl Expression {
    fn mysql_qualified(&self, prefix: &str) -> Result<String, BuildError> {
        match self {
            Self::Cursor {
                column,
                comparison,
                bytewise: false,
                null_matches: None,
            } => Ok(format!(
                "{prefix}`{column}` {} ?",
                match comparison {
                    std::cmp::Ordering::Less => "<",
                    std::cmp::Ordering::Equal => "=",
                    std::cmp::Ordering::Greater => ">",
                }
            )),
            Self::Test {
                column,
                op: Operator::IsNull,
                slots: 0,
            } => Ok(format!("{prefix}`{column}` IS NULL")),
            Self::Test {
                column,
                op: Operator::IsNotNull,
                slots: 0,
            } => Ok(format!("{prefix}`{column}` IS NOT NULL")),
            Self::False => Ok(String::from("FALSE")),
            Self::Test {
                column,
                op: Operator::In,
                slots,
            } if *slots > 0 && *slots <= 16 => Ok(format!(
                "{prefix}`{column}` IN ({})",
                vec!["?"; *slots].join(", ")
            )),
            Self::Test {
                column,
                op,
                slots: 1,
            } => {
                let token = match op {
                    Operator::Equal => "=",
                    Operator::Greater => ">",
                    Operator::Less => "<",
                    _ => return Err(BuildError::UnsupportedDialect),
                };
                Ok(format!("{prefix}`{column}` {token} ?"))
            }
            Self::And(pair) | Self::Or(pair) => Ok(format!(
                "({} {} {})",
                pair.0.mysql_qualified(prefix)?,
                if matches!(self, Self::And(_)) {
                    "AND"
                } else {
                    "OR"
                },
                pair.1.mysql_qualified(prefix)?
            )),
            _ => Err(BuildError::UnsupportedDialect),
        }
    }
}

impl<M: Model> Predicate<M> {
    pub(super) fn mysql_qualified(&self, prefix: &str) -> Result<String, BuildError> {
        self.expr.mysql_qualified(prefix)
    }
}
