//! Conflict targets and the explicit subset of inserted fields to replace.
use super::super::{
    schema::{IndexKey, IndexPredicate},
    Text,
};
use super::{BuildError, Column, FieldCode, Id, Insert, Model, Name};
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::marker::PhantomData;

/// A typed unique key. Conflicts skip the row until a replacement is specified.
/// Include all ownership columns in the key and back it with a unique index.
#[must_use]
pub struct Conflict<M: Model> {
    spec: ConflictSpec,
    model: PhantomData<M>,
}

#[derive(PartialEq, Eq)]
pub(super) struct ConflictSpec {
    pub(super) keys: Vec<IndexKey>,
    pub(super) predicate: Option<IndexPredicate>,
    pub(super) replacements: Vec<Name>,
    guards: Vec<(Name, Guard)>,
}

#[derive(PartialEq, Eq)]
enum Guard {
    Newer,
    Lower,
    Higher,
    Changed,
}

impl ConflictSpec {
    fn columns(&self) -> impl Iterator<Item = Name> + '_ {
        self.keys
            .iter()
            .map(|key| key.column())
            .chain(self.replacements.iter().copied())
    }

    fn newer(&self) -> Option<Name> {
        self.guards
            .iter()
            .find(|(_, guard)| *guard == Guard::Newer)
            .map(|(name, _)| *name)
    }
}

impl<M: Model> Conflict<M> {
    /// Start a target with one column of the unique index.
    pub fn on<T>(key: Column<M, T>) -> Self {
        Self::start(IndexKey::Column(key.name))
    }

    /// Match a PostgreSQL index on lower(column COLLATE "C") for ASCII text.
    pub fn on_lower(key: Column<M, Text>) -> Self {
        Self::start(IndexKey::Lower(key.name))
    }

    fn start(key: IndexKey) -> Self {
        Self {
            spec: ConflictSpec {
                keys: vec![key],
                predicate: None,
                replacements: Vec::new(),
                guards: Vec::new(),
            },
            model: PhantomData,
        }
    }

    /// Add another column of the same composite key.
    pub fn and<T>(self, key: Column<M, T>) -> Result<Self, BuildError> {
        self.add_key(IndexKey::Column(key.name))
    }

    /// Add a lowercase text expression to a composite conflict target.
    pub fn and_lower(self, key: Column<M, Text>) -> Result<Self, BuildError> {
        self.add_key(IndexKey::Lower(key.name))
    }

    fn add_key(mut self, key: IndexKey) -> Result<Self, BuildError> {
        if self
            .spec
            .keys
            .iter()
            .any(|other| other.column() == key.column())
        {
            return Err(BuildError::DuplicateColumn);
        }
        if self.spec.replacements.contains(&key.column()) {
            return Err(BuildError::ProtectedColumn);
        }
        self.spec.keys.push(key);
        Ok(self)
    }

    /// Infer a partial index on rows with a missing value.
    pub fn where_null<T>(self, column: Column<M, T>) -> Result<Self, BuildError> {
        self.predicate(IndexPredicate::IsNull(column.name))
    }

    /// Infer a partial index on rows with a present value.
    pub fn where_not_null<T>(self, column: Column<M, T>) -> Result<Self, BuildError> {
        self.predicate(IndexPredicate::IsNotNull(column.name))
    }

    fn predicate(mut self, predicate: IndexPredicate) -> Result<Self, BuildError> {
        if self.spec.predicate.is_some() {
            return Err(BuildError::DuplicatePredicate);
        }
        if self.spec.replacements.contains(&predicate.column()) {
            return Err(BuildError::ProtectedColumn);
        }
        self.spec.predicate = Some(predicate);
        Ok(self)
    }

    /// Update only for a strictly newer incoming version. Also copy that
    /// version from EXCLUDED. Require a positive, non-null version on every row.
    /// Equal or older inputs yield no returned row and no affected count.
    pub fn if_newer(self, version: Column<M, Id>) -> Result<Self, BuildError> {
        if self.spec.newer().is_some() {
            return Err(BuildError::DuplicatePredicate);
        }
        if version.nullable {
            return Err(BuildError::NullKey);
        }
        self.guarded(version, Guard::Newer)
    }

    /// Copy this field and apply the entire update only when its incoming
    /// value is strictly lower in PostgreSQL. A NULL on either side skips it.
    pub fn replace_if_lower<T: Ord>(self, column: Column<M, T>) -> Result<Self, BuildError> {
        self.guarded(column, Guard::Lower)
    }

    /// Copy this field and apply the entire update only when its incoming
    /// value is strictly higher in PostgreSQL. A NULL on either side skips it.
    pub fn replace_if_higher<T: Ord>(self, column: Column<M, T>) -> Result<Self, BuildError> {
        self.guarded(column, Guard::Higher)
    }

    /// Copy this field and require a change, including changes to or from NULL.
    /// All conditions must hold for the row to be updated.
    pub fn replace_if_changed<T>(self, column: Column<M, T>) -> Result<Self, BuildError> {
        self.guarded(column, Guard::Changed)
    }

    fn guarded<T>(mut self, column: Column<M, T>, guard: Guard) -> Result<Self, BuildError> {
        self = self.replace(column)?;
        self.spec.guards.push((column.name, guard));
        Ok(self)
    }

    /// Copy just this field from EXCLUDED on conflict. Repeat for additional fields.
    pub fn replace<T>(mut self, column: Column<M, T>) -> Result<Self, BuildError> {
        super::check_write::<M>(column.name, false)?;
        if self.spec.keys.iter().any(|key| key.column() == column.name)
            || self
                .spec
                .predicate
                .is_some_and(|p| p.column() == column.name)
        {
            return Err(BuildError::ProtectedColumn);
        }
        if self.spec.replacements.contains(&column.name) {
            return Err(BuildError::DuplicateColumn);
        }
        self.spec.replacements.push(column.name);
        Ok(self)
    }
}

pub(super) fn key_text(column: Name, bytes: &[u8]) -> Result<Text, BuildError> {
    Text::parse(bytes, 8192).map_err(|code| BuildError::InvalidValue { column, code })
}

impl<M: Model> Insert<M> {
    /// Use a typed conflict target. With no replacements the action is DO NOTHING.
    pub fn on_conflict(mut self, policy: Conflict<M>) -> Result<Self, BuildError> {
        if self.action.conflict.is_some() {
            return Err(BuildError::DuplicateColumn);
        }
        let spec = policy.spec;
        // A replacement has no expected version. DO NOTHING cannot change a row.
        if !spec.replacements.is_empty() {
            super::require_version::<M>(None)?;
        }
        // The same target also scopes find-or-create's fallback read.
        if self
            .protected_keys
            .iter()
            .any(|name| !spec.keys.contains(&IndexKey::Column(name)))
        {
            return Err(BuildError::ProtectedColumn);
        }
        for name in spec.columns() {
            self.check(name)?;
        }
        if let Some(test) = spec.predicate {
            self.check(test.column())?;
        }
        self.action.conflict = Some(spec);
        Ok(self)
    }

    /// Skip duplicate rows for a single unique key.
    pub fn on_conflict_do_nothing<T>(self, key: Column<M, T>) -> Result<Self, BuildError> {
        self.on_conflict(Conflict::on(key))
    }

    // A manual column descriptor can address the same SQL name with a
    // different type or nullability. Validate the actual bound value too.
    pub(super) fn check_conflict_values(&self) -> Result<(), BuildError> {
        let Some(spec) = &self.action.conflict else {
            return Ok(());
        };
        for key in &spec.keys {
            if let IndexKey::Lower(column) = *key {
                if let Some((_, Some(bytes))) = self.fields.iter().find(|(name, _)| *name == column)
                {
                    key_text(column, bytes)?;
                }
            }
        }
        if let Some(column) = spec.newer() {
            let (_, binding) = self
                .fields
                .iter()
                .find(|(name, _)| *name == column)
                .ok_or(BuildError::MissingAssignment { column })?;
            let bytes = binding.as_deref().ok_or(BuildError::NullKey)?;
            Id::parse(bytes).ok_or(BuildError::InvalidValue {
                column,
                code: FieldCode::InvalidId,
            })?;
        }
        Ok(())
    }

    pub(super) fn conflict_clause(&self) -> Result<String, BuildError> {
        let Some(spec) = &self.action.conflict else {
            return Ok(String::new());
        };
        let keys = spec
            .keys
            .iter()
            .map(|key| match key {
                IndexKey::Column(name) => format!(r#""{name}""#),
                IndexKey::Lower(name) => format!(r#"lower("{name}" COLLATE "C")"#),
            })
            .collect::<Vec<_>>();
        let mut sql = format!(" ON CONFLICT ({})", keys.join(", "));
        let predicate = spec.predicate.map(|test| match test {
            IndexPredicate::IsNull(name) => format!("\"{name}\" IS NULL"),
            IndexPredicate::IsNotNull(name) => format!("\"{name}\" IS NOT NULL"),
        });
        if let Some(test) = &predicate {
            sql.push_str(&format!(" WHERE {test}"));
        }
        self.check_conflict_values()?;
        if spec.replacements.is_empty() {
            sql.push_str(" DO NOTHING");
            return Ok(sql);
        }
        for name in spec.columns() {
            if !self.fields.iter().any(|(field, _)| *field == name) {
                return Err(BuildError::MissingAssignment { column: name });
            }
        }
        let mut updates: Vec<_> = spec
            .replacements
            .iter()
            .map(|name| format!("\"{name}\" = EXCLUDED.\"{name}\""))
            .collect();
        if let Some(column) = self.table.updated_at {
            let comparisons = spec
                .replacements
                .iter()
                .map(|name| format!(r#"pack_target."{name}" IS DISTINCT FROM EXCLUDED."{name}""#))
                .collect();
            updates.push(super::update_clock(column, "pack_target.", comparisons));
        }
        sql.push_str(" DO UPDATE SET ");
        sql.push_str(&updates.join(", "));
        // A full unique index with the same keys can also arbitrate a conflict.
        if let Some(test) = &predicate {
            sql.push_str(&format!(" WHERE pack_target.{test} AND EXCLUDED.{test}"));
        }
        for (index, (column, guard)) in spec.guards.iter().enumerate() {
            let op = match guard {
                Guard::Newer | Guard::Higher => ">",
                Guard::Lower => "<",
                Guard::Changed => "IS DISTINCT FROM",
            };
            sql.push_str(if predicate.is_some() || index > 0 {
                " AND "
            } else {
                " WHERE "
            });
            sql.push_str(&format!(
                r#"EXCLUDED."{column}" {op} pack_target."{column}""#
            ));
        }
        Ok(sql)
    }

    // The caller has aligned every row with this first row and verified that
    // all replacement keys have assignments. PostgreSQL only detects repeated
    // updates within one statement. Check keys across chunks too.
    // Only lower() expressions fold ASCII. Never rewrite the actual binding.
    pub(super) fn check_batch_keys(&self, rows: &[Self]) -> Result<(), BuildError> {
        let Some(spec) = &self.action.conflict else {
            return Ok(());
        };
        if spec.replacements.is_empty() {
            return Ok(());
        }
        let position = |name: Name| self.fields.iter().position(|(field, _)| *field == name);
        let indices = spec
            .keys
            .iter()
            .map(|&key| {
                let column = key.column();
                position(column)
                    .map(|slot| (slot, key))
                    .ok_or(BuildError::MissingAssignment { column })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let condition = spec.predicate.and_then(|p| {
            position(p.column()).map(|slot| (slot, matches!(p, IndexPredicate::IsNull(_))))
        });
        let mut seen = BTreeSet::new();
        for (row, insert) in rows.iter().enumerate() {
            if let Some((slot, want_null)) = condition {
                if insert.fields[slot].1.is_none() != want_null {
                    continue;
                }
            }
            let key: Option<Vec<_>> = indices
                .iter()
                .map(|&(i, key)| {
                    let bytes = insert.fields[i].1.as_deref()?;
                    Some(match key {
                        IndexKey::Column(_) => Cow::Borrowed(bytes),
                        IndexKey::Lower(_) => Cow::Owned(bytes.to_ascii_lowercase()),
                    })
                })
                .collect();
            if let Some(key) = key {
                if !seen.insert(key) {
                    return Err(BuildError::DuplicateConflictKey { row });
                }
            }
        }
        Ok(())
    }

    pub(super) fn insert_alias(&self) -> &'static str {
        if self
            .action
            .conflict
            .as_ref()
            .is_some_and(|s| !s.replacements.is_empty())
        {
            " AS pack_target"
        } else {
            ""
        }
    }
}
