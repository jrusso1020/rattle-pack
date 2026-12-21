//! Named rules for existing or newly declared tables.
use super::{Deferrable, IndexPredicate, Name, Names};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compare {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// Closed check expressions. SQL comparisons on NULL yield unknown,
/// which passes a CHECK. Use a required column to forbid NULL.
#[derive(Clone, Copy)]
pub enum CheckExpr {
    Columns(Name, Compare, Name),
    Integer(Name, Compare, i64),
    Text(Name, Compare, &'static str),
    NonEmptyRange(Name),
    IsNotNull(Name),
}

#[derive(Clone, Copy)]
pub struct Check {
    pub name: Name,
    pub table: Name,
    pub expression: CheckExpr,
    pub not_valid: bool,
}

impl Check {
    pub fn new(name: Name, table: Name, expression: CheckExpr) -> Self {
        Self {
            name,
            table,
            expression,
            not_valid: false,
        }
    }

    /// Enforce new writes now and scan historical rows with ValidateConstraint later.
    pub fn not_valid(mut self) -> Self {
        self.not_valid = true;
        self
    }
}

/// A named unique constraint with its own backing index.
/// Use a non-deferrable key for conflict handling.
#[derive(Clone, Copy)]
pub struct Unique {
    pub name: Name,
    pub table: Name,
    pub columns: Names,
    pub nulls_not_distinct: bool,
    pub deferrable: Deferrable,
}

impl Unique {
    pub fn new(name: Name, table: Name, columns: Names) -> Self {
        Self {
            name,
            table,
            columns,
            nulls_not_distinct: false,
            deferrable: Deferrable::NotDeferrable,
        }
    }

    /// Treat NULLs in the same position as equal (PostgreSQL 15+).
    pub fn nulls_not_distinct(mut self) -> Self {
        self.nulls_not_distinct = true;
        self
    }

    pub fn deferrable(mut self, timing: Deferrable) -> Self {
        self.deferrable = timing;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExclusionMethod {
    BTree,
    Gist,
}

#[derive(Clone, Copy)]
pub enum Exclude {
    Equal(Name),
    Overlaps(Name),
}

impl Exclude {
    pub fn column(self) -> Name {
        match self {
            Self::Equal(name) | Self::Overlaps(name) => name,
        }
    }
}

/// Reject two rows when all listed comparisons are true. The database
/// must provide the operator classes for the selected index method.
#[derive(Clone, Copy)]
pub struct Exclusion {
    pub name: Name,
    pub table: Name,
    pub method: ExclusionMethod,
    pub keys: &'static [Exclude],
    pub predicate: Option<IndexPredicate>,
    pub deferrable: Deferrable,
}

impl Exclusion {
    pub fn new(name: Name, table: Name, method: ExclusionMethod, keys: &'static [Exclude]) -> Self {
        Self {
            name,
            table,
            method,
            keys,
            predicate: None,
            deferrable: Deferrable::NotDeferrable,
        }
    }

    pub fn predicate(mut self, predicate: IndexPredicate) -> Self {
        self.predicate = Some(predicate);
        self
    }

    pub fn deferrable(mut self, timing: Deferrable) -> Self {
        self.deferrable = timing;
        self
    }
}
