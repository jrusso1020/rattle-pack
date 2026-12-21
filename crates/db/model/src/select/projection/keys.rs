//! Typed grouping keys, deterministic ordering and distinct projections.
use super::super::{verified, Dialect, Order};
use super::{
    render_names, BuildError, FetchError, Fields, Model, Projection, RawRows, Select, Term,
};

enum Mode {
    All,
    Distinct,
    First(Vec<&'static str>),
}

/// A selection ready for Database::pluck or Session::pluck.
/// A plain Select converts directly without changing its order or duplicates.
#[must_use]
pub struct Pluck<M: Model> {
    query: Select<M>,
    mode: Mode,
}

impl<M: Model> From<Select<M>> for Pluck<M> {
    fn from(query: Select<M>) -> Self {
        Self {
            query,
            mode: Mode::All,
        }
    }
}

impl<M: Model> Pluck<M> {
    pub(crate) fn fetch<P: Projection<M, Fields>, E, F>(
        mut self,
        fields: P,
        dialect: Dialect,
        execute: F,
    ) -> Result<Vec<P::Output>, FetchError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        let query = self.query.with_dialect(dialect);
        match self.mode {
            Mode::All => query.fetch_fields(fields, execute),
            Mode::Distinct => query.fetch_distinct(fields, execute),
            Mode::First(names) => {
                if dialect != Dialect::Postgres {
                    return Err(FetchError::Build(BuildError::UnsupportedDialect));
                }
                let mut sql = b"SELECT DISTINCT ON (".to_vec();
                render_names(&mut sql, &names);
                sql.extend_from_slice(b") ");
                query.project(sql, fields, execute)
            }
        }
    }
}

impl<M: Model> Select<M> {
    pub(super) fn key_names<K: Projection<M, Fields>>(
        &self,
        keys: &K,
    ) -> Result<Vec<&'static str>, BuildError> {
        let mut names = Vec::new();
        for term in self.terms::<Fields, K>(keys)? {
            let name = term.name().expect("field projections only contain columns");
            if names.contains(&name) {
                return Err(BuildError::DuplicateColumn);
            }
            names.push(name);
        }
        Ok(names)
    }

    pub(super) fn field_order(&self) -> Vec<(Term, Order)> {
        self.orderings
            .iter()
            .map(|&(name, dir)| (Term::Field(name), dir))
            .collect()
    }

    fn fetch_distinct<P: Projection<M, Fields>, E, F>(
        &self,
        fields: P,
        execute: F,
    ) -> Result<Vec<P::Output>, FetchError<E>>
    where
        F: FnOnce(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        let names = self.key_names(&fields).map_err(FetchError::Build)?;
        if self.orderings.iter().any(|(name, _)| !names.contains(name)) {
            return Err(FetchError::Build(BuildError::DistinctOrder));
        }
        let mut sql = b"SELECT DISTINCT ".to_vec();
        render_names(&mut sql, &names);
        let number = self.render_source(&mut sql);
        self.finish_keys(&mut sql, self.field_order(), &names, number);
        self.read_projection(&sql, names.len(), fields, execute)
    }

    /// Return each combination of projected fields once, before applying the limit.
    pub fn distinct(self) -> Pluck<M> {
        Pluck {
            query: self,
            mode: Mode::Distinct,
        }
    }

    /// PostgreSQL only. Start the ordering with the keys and end with a unique
    /// tie breaker. Only the first row per key will supply projected values.
    pub fn distinct_on<K: Projection<M, Fields>>(self, keys: K) -> Result<Pluck<M>, BuildError> {
        let names = self.key_names(&keys)?;
        if !has_winner_order(&self.orderings, &names) {
            return Err(BuildError::DistinctOrder);
        }
        Ok(Pluck {
            query: self,
            mode: Mode::First(names),
        })
    }

    // A unique key tuple resolves ties before the limit is applied.
    pub(super) fn finish_keys(
        &self,
        sql: &mut Vec<u8>,
        mut orderings: Vec<(Term, Order)>,
        keys: &[&'static str],
        number: u8,
    ) {
        for &key in keys {
            if !orderings
                .iter()
                .any(|(term, _)| matches!(term, Term::Field(name) if *name == key))
            {
                orderings.push((Term::Field(key), Order::Asc));
            }
        }
        for (index, (term, direction)) in orderings.iter().enumerate() {
            sql.extend_from_slice(if index == 0 { b" ORDER BY " } else { b", " });
            term.render(sql);
            sql.extend_from_slice(match direction {
                Order::Asc => b" ASC",
                Order::Desc => b" DESC",
            });
        }
        sql.extend_from_slice(b" LIMIT ");
        verified::append_placeholder(sql, self.dialect == Dialect::Sqlite, number);
    }
}

// PostgreSQL chooses the first row for each key. The exact key prefix
// identifies the group. Require one more ordering field to choose a row.
fn has_winner_order(order: &[(&str, Order)], keys: &[&str]) -> bool {
    for (index, &(name, _)) in order.iter().enumerate() {
        if let Some(&key) = keys.get(index) {
            if key != name {
                return false;
            }
        } else if !keys.contains(&name) {
            return true;
        }
    }
    false
}
