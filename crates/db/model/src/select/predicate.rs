//! Nonempty, model-specific expressions for SELECT.
use super::{
    quoted, verified, BindValue, BuildError, Column, LikePattern, Model, PhantomData, Text,
    MAX_FILTERS,
};

#[derive(Clone, Copy)]
enum Operator {
    Like,
    ILike,
    Equal,
    Greater,
    Less,
    IsNull,
    IsNotNull,
    In,
    AnyId,
    AnyUuid,
}

#[derive(Clone)]
enum Expression {
    Test {
        column: &'static str,
        op: Operator,
        slots: usize,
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

impl<M: Model, K: super::super::AssociationKey> Column<M, K> {
    // Both closed key types have canonical encodings with no array delimiters.
    pub(crate) fn any_id(&self, ids: &[K]) -> Predicate<M> {
        let mut array = vec![b'{'];
        for (index, id) in ids.iter().enumerate() {
            if index > 0 {
                array.push(b',');
            }
            array.extend(id.to_bind_bytes());
        }
        array.push(b'}');
        self.test(
            if K::UUID {
                Operator::AnyUuid
            } else {
                Operator::AnyId
            },
            vec![array],
        )
    }
}

impl<M: Model> Column<M, Text> {
    pub fn like(&self, pattern: LikePattern<'_>) -> Result<Predicate<M>, BuildError> {
        Ok(self.test(Operator::Like, vec![pattern.encode()?]))
    }

    pub fn ilike(&self, pattern: LikePattern<'_>) -> Result<Predicate<M>, BuildError> {
        Ok(self.test(Operator::ILike, vec![pattern.encode()?]))
    }
}

impl<M: Model> Predicate<M> {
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

    pub(super) fn render(&self, sql: &mut Vec<u8>, sqlite: bool, number: &mut u8) {
        self.render_qualified(sql, sqlite, number, b"");
    }

    pub(super) fn render_qualified(
        &self,
        sql: &mut Vec<u8>,
        sqlite: bool,
        number: &mut u8,
        prefix: &'static [u8],
    ) {
        self.expr.render(sql, sqlite, number, prefix);
    }
}

impl Expression {
    fn allowed(&self, columns: &[&str]) -> bool {
        match self {
            Self::Test { column, .. } => columns.contains(column),
            Self::Not(expr) => expr.allowed(columns),
            Self::And(pair) | Self::Or(pair) => pair.0.allowed(columns) && pair.1.allowed(columns),
        }
    }

    fn render(&self, sql: &mut Vec<u8>, sqlite: bool, number: &mut u8, prefix: &'static [u8]) {
        match self {
            Self::And(pair) | Self::Or(pair) => {
                sql.push(b'(');
                pair.0.render(sql, sqlite, number, prefix);
                sql.extend_from_slice(if matches!(self, Self::And(_)) {
                    b" AND "
                } else {
                    b" OR "
                });
                pair.1.render(sql, sqlite, number, prefix);
                sql.push(b')');
            }
            Self::Not(expr) => {
                sql.extend_from_slice(b"NOT (");
                expr.render(sql, sqlite, number, prefix);
                sql.push(b')');
            }
            Self::Test { column, op, slots } => {
                sql.extend_from_slice(prefix);
                quoted(sql, column);
                sql.extend_from_slice(match op {
                    Operator::Like => b" LIKE ",
                    Operator::ILike => b" ILIKE ",
                    Operator::Equal => b" = ",
                    Operator::IsNull => b" IS NULL",
                    Operator::IsNotNull => b" IS NOT NULL",
                    Operator::Greater => b" > ",
                    Operator::Less => b" < ",
                    Operator::In => b" IN (",
                    Operator::AnyId | Operator::AnyUuid => b" = ANY(",
                });
                for slot in 0..*slots {
                    if slot != 0 {
                        sql.extend_from_slice(b", ");
                    }
                    verified::append_placeholder(sql, sqlite, *number);
                    *number += 1;
                }
                match op {
                    Operator::In => sql.push(b')'),
                    Operator::AnyUuid => sql.extend_from_slice(b"::uuid[])"),
                    Operator::AnyId => sql.extend_from_slice(b"::bigint[])"),
                    Operator::Like | Operator::ILike => sql.extend_from_slice(b" ESCAPE '!'"),
                    _ => {}
                }
            }
        }
    }
}
