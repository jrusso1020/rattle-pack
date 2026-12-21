//! Read-only named projections. Each reference carries its complete scope.
use super::super::super::{quoted, Predicate, Table};
use super::*;
use std::marker::PhantomData;
use std::sync::Arc;

// Only the checked SQL renderer is erased. The caller still supplies a typed
// output projection for each use, and field names come from the definition.
type Render = dyn Fn(&mut Vec<u8>, &mut Vec<Vec<u8>>) + Send + Sync;
struct Definition {
    name: &'static str,
    terms: usize,
    bindings: usize,
    render: Box<Render>,
}

#[derive(Default, Clone)]
pub(super) struct Scope(Vec<Arc<Definition>>);

impl Scope {
    // Dependencies precede users. Two references to a single definition
    // share one set of parameters, even if reached through separate branches.
    pub(super) fn merge(mut self, other: Self) -> Result<Self, BuildError> {
        for entry in other.0 {
            if let Some(existing) = self.0.iter().find(|item| item.name == entry.name) {
                if !Arc::ptr_eq(existing, &entry) {
                    return Err(BuildError::DuplicateCte);
                }
            } else {
                self.0.push(entry);
            }
        }
        Ok(self)
    }

    pub(super) fn check(&self, terms: usize, bindings: usize) -> Result<(), BuildError> {
        if terms + self.0.iter().map(|d| d.terms).sum::<usize>() > MAX_FILTERS {
            return Err(BuildError::TooManyFilters);
        }
        // All projected pages include a final LIMIT, accounted for separately
        // by the filter budget check.
        let used = self.0.iter().map(|d| d.bindings).sum();
        if !verified::fits_filter_slots(used, bindings - 1) {
            return Err(BuildError::TooManyBindings);
        }
        Ok(())
    }

    pub(super) fn render<S: Operand>(
        &self,
        source: &S,
        sql: &mut Vec<u8>,
        bindings: &mut Vec<Vec<u8>>,
    ) {
        if self.0.is_empty() {
            source.render(sql, bindings);
            return;
        }
        // Keep SELECT at the adapter boundary and the visible result's order
        // and limit outside the derived table.
        sql.extend_from_slice(b"SELECT * FROM (WITH ");
        for (i, entry) in self.0.iter().enumerate() {
            if i > 0 {
                sql.extend_from_slice(b", ");
            }
            quoted(sql, entry.name);
            sql.extend_from_slice(b" AS (");
            (entry.render)(sql, bindings);
            sql.push(b')');
        }
        sql.push(b' ');
        source.body(sql, bindings);
        sql.extend_from_slice(b") AS result");
        source.finish(sql, bindings);
    }
}

/// A named, reusable PostgreSQL projection. Create with Projected::cte.
#[must_use]
pub struct Cte<M: Model> {
    name: &'static str,
    columns: Vec<&'static str>,
    scope: Scope,
    model: PhantomData<M>,
}

impl<S: Operand + Send + Sync + 'static> Projected<S> {
    /// Define a nonrecursive common table expression from a bounded projection.
    /// Reuse the returned handle to share the definition within a statement.
    pub fn cte(self, name: &'static str) -> Result<Cte<S::Root>, BuildError> {
        if !verified::valid_identifier(name.as_bytes()) {
            return Err(BuildError::InvalidIdentifier);
        }
        let mut scope = self.scope;
        if scope.0.iter().any(|d| d.name == name) {
            return Err(BuildError::DuplicateCte);
        }
        let columns = self.source.names().to_vec();
        let source = self.source;
        scope.0.push(Arc::new(Definition {
            name,
            terms: self.terms,
            bindings: self.bindings,
            render: Box::new(move |sql, bindings| source.render(sql, bindings)),
        }));
        scope.check(0, 1)?;
        Ok(Cte {
            name,
            columns,
            scope,
            model: PhantomData,
        })
    }
}

/// A filtered reference to a common table expression.
pub struct CtePage<M: Model, P> {
    name: &'static str,
    columns: Vec<&'static str>,
    names: Vec<&'static str>,
    fields: P,
    filters: Vec<Predicate<M>>,
    orderings: Vec<(&'static str, Order)>,
    limit: PageLimit,
}

impl<M: Model> Cte<M> {
    /// Select any of the exported fields. Each call starts an independent page.
    pub fn project<P: Projection<M, Fields>>(
        &self,
        fields: P,
        limit: PageLimit,
    ) -> Result<Projected<CtePage<M, P>>, BuildError> {
        let names = Table::<M>::field_names_for(&self.columns, &fields)?;
        Ok(Projected {
            source: CtePage {
                name: self.name,
                columns: self.columns.clone(),
                names,
                fields,
                limit,
                filters: Vec::new(),
                orderings: Vec::new(),
            },
            terms: 0,
            bindings: 1,
            scope: self.scope.clone(),
        })
    }
}

impl<M: Model, P> Projected<CtePage<M, P>> {
    /// Filter by an exported column, even when omitted from the result page.
    pub fn filter(&mut self, predicate: Predicate<M>) -> Result<&mut Self, BuildError> {
        predicate.check_columns(&self.source.columns)?;
        let terms = self.terms + predicate.terms;
        let bindings = self.bindings + predicate.bindings.len();
        self.scope.check(terms, bindings)?;
        self.terms = terms;
        self.bindings = bindings;
        self.source.filters.push(predicate);
        Ok(self)
    }
}

impl<M: Model, P: Projection<M, Fields>> Operand for CtePage<M, P> {
    type Root = M;
    type Output = P::Output;
    fn names(&self) -> &[&'static str] {
        &self.names
    }
    fn orderings(&self) -> &[(&'static str, Order)] {
        &self.orderings
    }
    fn orderings_mut(&mut self) -> &mut Vec<(&'static str, Order)> {
        &mut self.orderings
    }
    fn limit(&self) -> PageLimit {
        self.limit
    }

    fn body(&self, sql: &mut Vec<u8>, bindings: &mut Vec<Vec<u8>>) {
        sql.extend_from_slice(b"SELECT ");
        render_names(sql, &self.names);
        sql.extend_from_slice(b" FROM ");
        quoted(sql, self.name);
        let mut next = bindings.len() as u8 + 1;
        for (i, filter) in self.filters.iter().enumerate() {
            sql.extend_from_slice(if i == 0 { b" WHERE " } else { b" AND " });
            filter.render(sql, false, &mut next, self.name);
            bindings.extend(filter.bindings.iter().cloned());
        }
    }

    fn read(&self, row: &Row<'_>) -> Result<Self::Output, RowError> {
        self.fields.read(row, &mut 0, None)
    }
}
