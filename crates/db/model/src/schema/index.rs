//! Index keys and covering columns for typed schema changes.
use super::super::Order;
use super::{IndexKey, IndexPredicate, Name, Names, SchemaError};

/// Built-in PostgreSQL access methods.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexMethod {
    BTree,
    Hash,
    Gin,
    Gist,
    SpGist,
    Brin,
}

impl From<Name> for IndexKey {
    fn from(name: Name) -> Self {
        Self::Column(name)
    }
}

/// PostgreSQL operator class for a single index key.
/// Trigram classes take the schema where pg_trgm is installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperatorClass {
    TextPattern,
    JsonbPath,
    GinTrgm(Name),
    GistTrgm(Name),
    /// A custom class. PostgreSQL checks its method and input type.
    Named {
        schema: Name,
        name: Name,
    },
}

impl OperatorClass {
    /// Attach this class to one column or expression, leaving other keys unchanged.
    pub fn on(self, key: impl Into<IndexKey>) -> IndexTerm {
        IndexTerm {
            key: key.into(),
            opclass: Some(self),
            order: None,
        }
    }

    fn validate(self, method: IndexMethod, index: Name) -> Result<(), SchemaError> {
        let required = match self {
            Self::TextPattern => IndexMethod::BTree,
            Self::JsonbPath => IndexMethod::Gin,
            Self::GinTrgm(schema) => {
                super::identifier(schema)?;
                IndexMethod::Gin
            }
            Self::GistTrgm(schema) => {
                super::identifier(schema)?;
                IndexMethod::Gist
            }
            Self::Named { schema, name } => {
                super::identifier(schema)?;
                return super::identifier(name);
            }
        };
        if method != required {
            return Err(SchemaError::InvalidIndex(index));
        }
        Ok(())
    }
}

/// One index key, including its optional operator class and sort direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndexTerm {
    pub key: IndexKey,
    pub opclass: Option<OperatorClass>,
    pub order: Option<Order>,
}

impl From<IndexKey> for IndexTerm {
    fn from(key: IndexKey) -> Self {
        Self {
            key,
            opclass: None,
            order: None,
        }
    }
}

impl From<Name> for IndexTerm {
    fn from(name: Name) -> Self {
        IndexKey::Column(name).into()
    }
}

/// A named index in the migration's schema. Key order is significant.
/// Use [super::Change::CreateIndex] to install it.
#[derive(Clone)]
pub struct Index {
    pub name: Name,
    pub table: Name,
    pub method: IndexMethod,
    pub keys: Vec<IndexTerm>,
    pub include: Names,
    pub unique: bool,
    pub nulls_not_distinct: bool,
    pub predicate: Option<IndexPredicate>,
}

impl Index {
    /// Start a B-tree. Add at least one key before rendering.
    pub fn new(name: Name, table: Name) -> Self {
        Self {
            name,
            table,
            method: IndexMethod::BTree,
            keys: Vec::new(),
            include: &[],
            unique: false,
            nulls_not_distinct: false,
            predicate: None,
        }
    }

    pub fn using(mut self, method: IndexMethod) -> Self {
        self.method = method;
        self
    }

    /// A column name or expression with the access method's default ordering.
    pub fn key(mut self, key: impl Into<IndexTerm>) -> Self {
        self.keys.push(key.into());
        self
    }

    /// Append a B-tree key with explicit ordering and optional NULL placement.
    pub fn order_by(mut self, key: impl Into<IndexTerm>, order: Order) -> Self {
        let mut term = key.into();
        term.order = Some(order);
        self.keys.push(term);
        self
    }

    /// Store columns in the index without making them part of the search or unique key.
    pub fn include(mut self, columns: Names) -> Self {
        self.include = columns;
        self
    }

    pub fn unique(mut self) -> Self {
        self.unique = true;
        self
    }

    /// Require NULLs to compare equal for a unique index (PostgreSQL 15+).
    pub fn nulls_not_distinct(mut self) -> Self {
        self.nulls_not_distinct = true;
        self
    }

    pub fn predicate(mut self, predicate: IndexPredicate) -> Self {
        self.predicate = Some(predicate);
        self
    }

    /// Check a standalone index using the same rules as a migration over
    /// an inherited table. PostgreSQL checks the live column types.
    pub fn validate(&self) -> Result<(), SchemaError> {
        super::validate(&[super::Change::CreateIndex(self.clone())]).map(|_| ())
    }

    pub(super) fn validate_options(&self) -> Result<(), SchemaError> {
        use IndexMethod::*;
        let ordered = self.keys.iter().any(|term| term.order.is_some());
        if self.keys.len() + self.include.len() > 32
            || (self.nulls_not_distinct && !self.unique)
            || (self.method != BTree && (self.unique || ordered))
            || (matches!(self.method, Hash | SpGist) && self.keys.len() > 1)
            || (!self.include.is_empty() && !matches!(self.method, BTree | Gist | SpGist))
        {
            return Err(SchemaError::InvalidIndex(self.name));
        }
        for term in &self.keys {
            if let Some(class) = term.opclass {
                class.validate(self.method, self.name)?;
            }
        }
        for (i, name) in self.include.iter().enumerate() {
            super::identifier(name)?;
            if self.include[..i].contains(name)
                || self
                    .keys
                    .iter()
                    .any(|term| term.key == IndexKey::Column(name))
            {
                return Err(SchemaError::Duplicate(name));
            }
        }
        Ok(())
    }
}
