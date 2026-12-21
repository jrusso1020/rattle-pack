//! Grouped reports share projections, row bounds and parameter accounting with SELECT.
use super::super::{verified, BindValue, Dialect, Order, Param, PhantomData, MAX_ORDERINGS};
use super::{
    fetch_decoded, render_list, render_names, Aggregate, Aggregates, BuildError, Date, Decimal,
    FetchError, Fields, Id, LocalTimestamp, Model, Projection, RawRows, Row, Select, Term, Text,
    Time, Timestamp, MAX_COLUMNS,
};

/// One pair per group. Either half can be a scalar or tuple.
pub type GroupedRows<K, A> = Vec<(K, A)>;

/// A comparison evaluated after grouping. Create with a typed aggregate method.
#[must_use]
pub struct Having<M: Model> {
    term: Term,
    operator: &'static [u8],
    value: Vec<u8>,
    model: PhantomData<M>,
}

// The threshold type follows the PostgreSQL result, even when that result
// is nullable. NULL aggregates never satisfy an ordinary comparison.
macro_rules! comparisons {
    ($result:ty, $input:ty, $encode:expr) => {
        impl<M: Model, T> Aggregate<M, T, $result> {
            fn compare(self, operator: &'static [u8], value: &$input) -> Having<M> {
                Having {
                    term: self.term(),
                    operator,
                    value: ($encode)(value),
                    model: PhantomData,
                }
            }
            pub fn eq(self, value: &$input) -> Having<M> {
                self.compare(b" = ", value)
            }
            pub fn gt(self, value: &$input) -> Having<M> {
                self.compare(b" > ", value)
            }
            pub fn gte(self, value: &$input) -> Having<M> {
                self.compare(b" >= ", value)
            }
            pub fn lt(self, value: &$input) -> Having<M> {
                self.compare(b" < ", value)
            }
            pub fn lte(self, value: &$input) -> Having<M> {
                self.compare(b" <= ", value)
            }
        }
    };
}
comparisons!(u64, u64, |n: &u64| i64::try_from(*n)
    .map(|v| v.to_bind_bytes())
    .unwrap_or_default());
comparisons!(Option<i128>, i128, |n: &i128| n.to_string().into_bytes());
comparisons!(Option<Decimal>, Decimal, BindValue::to_bind_bytes);
comparisons!(Option<Id>, Id, BindValue::to_bind_bytes);
comparisons!(Option<Text>, Text, BindValue::to_bind_bytes);
comparisons!(Option<Date>, Date, BindValue::to_bind_bytes);
comparisons!(Option<Time>, Time, BindValue::to_bind_bytes);
comparisons!(
    Option<LocalTimestamp>,
    LocalTimestamp,
    BindValue::to_bind_bytes
);
comparisons!(Option<Timestamp>, Timestamp, BindValue::to_bind_bytes);
comparisons!(Option<i64>, i64, BindValue::to_bind_bytes);

/// A filtered selection grouped by typed keys. The limit applies to output groups.
#[must_use]
pub struct GroupBy<M: Model, K> {
    query: Select<M>,
    keys: K,
    names: Vec<&'static str>,
    having: Vec<Having<M>>,
    orderings: Vec<(Term, Order)>,
}

impl<M: Model> Select<M> {
    /// Group all matching rows. Existing ordering must refer to grouping keys.
    pub fn group_by<K: Projection<M, Fields>>(self, keys: K) -> Result<GroupBy<M, K>, BuildError> {
        let names = self.key_names(&keys)?;
        if self.orderings.iter().any(|(name, _)| !names.contains(name)) {
            return Err(BuildError::UngroupedOrder);
        }
        let orderings = self.field_order();
        Ok(GroupBy {
            query: self,
            keys,
            names,
            having: vec![],
            orderings,
        })
    }
}

impl<M: Model, K: Projection<M, Fields>> GroupBy<M, K> {
    /// Require one more condition. The original scope and other conditions still apply.
    pub fn having(&mut self, condition: Having<M>) -> Result<&mut Self, BuildError> {
        self.query.check_term(condition.term)?;
        if condition.value.is_empty() || condition.value.len() > 8192 {
            return Err(BuildError::InvalidBinding);
        }
        let total = self.having.len() + 1;
        self.query.check_filter_room(total, total)?;
        self.having.push(condition);
        Ok(self)
    }

    /// Order by a calculation. Remaining key columns break ties in ascending order.
    pub fn order_by<T, R>(
        &mut self,
        measure: Aggregate<M, T, R>,
        direction: Order,
    ) -> Result<&mut Self, BuildError> {
        let term = measure.term();
        self.query.check_term(term)?;
        if self.orderings.len() >= MAX_ORDERINGS {
            return Err(BuildError::TooManyOrderings);
        }
        self.orderings.push((term, direction));
        Ok(self)
    }

    pub(crate) fn fetch<A: Projection<M, Aggregates>, E, F>(
        mut self,
        measures: A,
        dialect: Dialect,
        execute: F,
    ) -> Result<GroupedRows<K::Output, A::Output>, FetchError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        let query = self.query.with_dialect(dialect);
        let terms = query
            .terms::<Aggregates, A>(&measures)
            .map_err(FetchError::Build)?;
        let width = self.names.len() + terms.len();
        if width > MAX_COLUMNS {
            return Err(FetchError::Build(BuildError::ColumnCount));
        }
        let mut sql = b"SELECT ".to_vec();
        render_names(&mut sql, &self.names);
        sql.extend_from_slice(b", ");
        render_list(&mut sql, &terms);
        let mut number = query.render_source(&mut sql);
        sql.extend_from_slice(b" GROUP BY ");
        render_names(&mut sql, &self.names);
        let sqlite = dialect == Dialect::Sqlite;
        let mut values = query.filter_values();
        for (index, condition) in self.having.into_iter().enumerate() {
            sql.extend_from_slice(if index == 0 { b" HAVING " } else { b" AND " });
            condition.term.render(&mut sql);
            sql.extend_from_slice(condition.operator);
            verified::append_placeholder(&mut sql, sqlite, number);
            number += 1;
            values.push(condition.value);
        }
        query.finish_keys(&mut sql, self.orderings, &self.names, number);
        values.push(Param::Limit(query.limit).to_bytes());
        let sql = std::str::from_utf8(&sql).expect("SELECT uses ASCII syntax");
        fetch_decoded(sql, values, query.max_rows(), execute, |raw| {
            let row = Row::new(raw, width)?;
            let mut index = 0;
            let key = self.keys.read(&row, &mut index, None)?;
            let result = measures.read(&row, &mut index, None)?;
            Ok((key, result))
        })
    }
}
