//! Bounded PostgreSQL set expressions. Every node is a page.
use super::super::{
    render_orderings, sealed, verified, Column, Dialect, Order, PageLimit, Param, ReadQuery, Sort,
    MAX_FILTERS, MAX_ORDERINGS,
};
use super::{
    fetch_decoded, render_names, BuildError, FetchError, Fields, Model, Projection, RawRows, Row,
    RowError, Select,
};

mod cte;
use cte::Scope;
pub use cte::{Cte, CtePage};

/// A projected page or combination, executable with Database::all or Session::all.
#[must_use]
pub struct Projected<S> {
    source: S,
    scope: Scope,
    terms: usize,
    bindings: usize,
}

/// One projection built by Select::project.
pub struct FieldPage<M: Model, P> {
    query: Select<M>,
    names: Vec<&'static str>,
    fields: P,
}

/// A pair of compatible pages with its own order and limit.
pub struct SetPair<L, R> {
    left: L,
    right: R,
    operation: Operation,
    all: bool,
    orderings: Vec<(&'static str, Sort)>,
    limit: PageLimit,
}

enum Operation {
    Union,
    Intersect,
    Except,
}

// Private module. Only checked field projections and their combinations can
// supply SQL, and each level retains its own typed row decoder.
pub trait Operand {
    type Root: Model;
    type Output;
    fn names(&self) -> &[&'static str];
    fn limit(&self) -> PageLimit;
    fn orderings(&self) -> &[(&'static str, Sort)];
    fn orderings_mut(&mut self) -> &mut Vec<(&'static str, Sort)>;
    fn body(&self, sql: &mut Vec<u8>, bindings: &mut Vec<Vec<u8>>);

    fn finish(&self, sql: &mut Vec<u8>, bindings: &mut Vec<Vec<u8>>) {
        render_orderings(sql, self.orderings());
        sql.extend_from_slice(b" LIMIT ");
        bindings.push(Param::Limit(self.limit()).to_bytes());
        verified::append_placeholder(sql, false, bindings.len() as u8);
    }

    fn render(&self, sql: &mut Vec<u8>, bindings: &mut Vec<Vec<u8>>) {
        self.body(sql, bindings);
        self.finish(sql, bindings);
    }
    fn read(&self, row: &Row<'_>) -> Result<Self::Output, RowError>;
}

impl<M: Model> Select<M> {
    /// Project distinct column names for a PostgreSQL set operation or named query.
    /// Apply branch filters and order before projecting. Nullable fields use optional().
    pub fn project<P: Projection<M, Fields>>(
        mut self,
        fields: P,
    ) -> Result<Projected<FieldPage<M, P>>, BuildError> {
        let names = self.table.field_names(&fields)?;
        self.with_dialect(Dialect::Postgres);
        Ok(Projected {
            scope: Scope::default(),
            terms: self.filters.iter().map(|p| p.terms).sum(),
            bindings: 1 + self.filters.iter().map(|p| p.bindings.len()).sum::<usize>(),
            source: FieldPage {
                query: self,
                names,
                fields,
            },
        })
    }
}

impl<M: Model, P: Projection<M, Fields>> Operand for FieldPage<M, P> {
    type Root = M;
    type Output = P::Output;

    fn names(&self) -> &[&'static str] {
        &self.names
    }
    fn limit(&self) -> PageLimit {
        self.query.limit
    }

    fn orderings(&self) -> &[(&'static str, Sort)] {
        &self.query.orderings
    }
    fn orderings_mut(&mut self) -> &mut Vec<(&'static str, Sort)> {
        &mut self.query.orderings
    }

    fn body(&self, sql: &mut Vec<u8>, bindings: &mut Vec<Vec<u8>>) {
        sql.extend_from_slice(b"SELECT ");
        render_names(sql, &self.names);
        self.query.render_source_from(sql, bindings.len() as u8 + 1);
        bindings.extend(self.query.filter_values());
    }

    fn read(&self, row: &Row<'_>) -> Result<Self::Output, RowError> {
        self.fields.read(row, &mut 0, None)
    }
}

impl<L: Operand, R: Operand<Output = L::Output>> Operand for SetPair<L, R> {
    type Root = L::Root;
    type Output = L::Output;

    fn names(&self) -> &[&'static str] {
        self.left.names()
    }
    fn limit(&self) -> PageLimit {
        self.limit
    }

    fn orderings(&self) -> &[(&'static str, Sort)] {
        &self.orderings
    }
    fn orderings_mut(&mut self) -> &mut Vec<(&'static str, Sort)> {
        &mut self.orderings
    }

    fn body(&self, sql: &mut Vec<u8>, bindings: &mut Vec<Vec<u8>>) {
        // The adapter expects a leading SELECT. The derived table exposes
        // only the projected fields, with names from the left branch.
        sql.extend_from_slice(b"SELECT * FROM ((");
        self.left.render(sql, bindings);
        sql.extend_from_slice(match self.operation {
            Operation::Union => b") UNION ",
            Operation::Intersect => b") INTERSECT ",
            Operation::Except => b") EXCEPT ",
        });
        if self.all {
            sql.extend_from_slice(b"ALL ");
        }
        sql.push(b'(');
        self.right.render(sql, bindings);
        sql.extend_from_slice(b")) AS combined");
    }

    fn read(&self, row: &Row<'_>) -> Result<Self::Output, RowError> {
        // SQL exposes no origin tag. Check complete rows so that field-specific
        // validators from different models are never mixed within a tuple.
        let left = self.left.read(row);
        match self.operation {
            Operation::Union => left.or_else(|_| self.right.read(row)),
            Operation::Intersect => {
                let value = left?;
                self.right.read(row)?;
                Ok(value)
            }
            Operation::Except => left,
        }
    }
}

macro_rules! operation {
    ($name:ident, $op:ident, $all:literal, $doc:literal) => {
        #[doc = $doc]
        pub fn $name<R: Operand<Output = L::Output>>(
            self,
            other: Projected<R>,
            limit: PageLimit,
        ) -> Result<Projected<SetPair<L, R>>, BuildError> {
            self.combine(other, limit, Operation::$op, $all)
        }
    };
}

impl<L: Operand> Projected<L> {
    operation!(
        union,
        Union,
        false,
        "Return distinct rows appearing in either page."
    );
    operation!(
        union_all,
        Union,
        true,
        "Return both pages including duplicates."
    );
    operation!(
        intersect,
        Intersect,
        false,
        "Return distinct rows common to both pages."
    );
    operation!(
        intersect_all,
        Intersect,
        true,
        "Keep the smaller multiplicity of each common row."
    );
    operation!(
        except,
        Except,
        false,
        "Return distinct left rows absent from the right page."
    );
    operation!(
        except_all,
        Except,
        true,
        "Subtract right occurrences from the left page."
    );

    fn combine<R: Operand<Output = L::Output>>(
        self,
        other: Projected<R>,
        limit: PageLimit,
        operation: Operation,
        all: bool,
    ) -> Result<Projected<SetPair<L, R>>, BuildError> {
        let terms = self.terms + other.terms;
        let bindings = self.bindings + other.bindings + 1;
        let scope = self.scope.merge(other.scope)?;
        scope.check(terms, bindings)?;
        Ok(Projected {
            terms,
            bindings,
            scope,
            source: SetPair {
                left: self.source,
                right: other.source,
                operation,
                all,
                orderings: Vec::new(),
                limit,
            },
        })
    }

    /// Order a projected page by an output field. Set operations take their
    /// names from the leftmost selection.
    pub fn order_by<T>(
        &mut self,
        column: &Column<L::Root, T>,
        order: Order,
    ) -> Result<&mut Self, BuildError> {
        if !self.source.names().contains(&column.name) {
            return Err(BuildError::UnknownColumn);
        }
        if self.source.orderings().len() == MAX_ORDERINGS {
            return Err(BuildError::TooManyOrderings);
        }
        self.source
            .orderings_mut()
            .push((column.name, order.into()));
        Ok(self)
    }
}

impl<S: Operand> sealed::Sealed for Projected<S> {}
impl<S: Operand> ReadQuery for Projected<S> {
    type Output = S::Output;

    fn run<E, F>(self, dialect: Dialect, execute: F) -> Result<Vec<Self::Output>, FetchError<E>>
    where
        F: FnMut(&str, &[&[u8]], usize) -> Result<RawRows, E>,
    {
        if dialect != Dialect::Postgres {
            return Err(FetchError::Build(BuildError::UnsupportedDialect));
        }
        let mut sql = Vec::new();
        let mut bindings = Vec::with_capacity(self.bindings);
        self.scope.render(&self.source, &mut sql, &mut bindings);
        let sql = std::str::from_utf8(&sql).expect("projected queries use ASCII syntax");
        let width = self.source.names().len();
        fetch_decoded(sql, bindings, self.source.limit().get(), execute, |raw| {
            self.source.read(&Row::new(raw, width)?)
        })
    }
}
