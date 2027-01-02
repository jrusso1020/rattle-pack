//! MySQL-only structural renderer; source also used by the native package.
use crate::Error;
use pack_db::{Id, RawRows, WriteDescriptor, WriteKind};
pub(super) struct Plan {
    pub kind: WriteKind,
    pub sql: String,
    pub bindings: Vec<Option<Vec<u8>>>,
    pub read: String,
    pub matched_read: String,
    pub predicates: Vec<Option<Vec<u8>>>,
    pub key: Vec<u8>,
    pub version: Option<(usize, Id, usize)>,
}
impl Plan {
    pub fn mutation_bindings(&self, before: &RawRows) -> Result<Vec<Option<Vec<u8>>>, Error> {
        let mut bindings = self.bindings.clone();
        if let Some((column, expected, slot)) = self.version {
            let actual = before
                .first()
                .and_then(|r| r.get(column))
                .and_then(|v| v.as_deref())
                .and_then(Id::parse)
                .ok_or(Error::Result)?;
            if actual != expected {
                return Err(Error::Result);
            }
            let next = actual
                .get()
                .checked_add(1)
                .and_then(Id::new)
                .ok_or(Error::Result)?;
            *bindings.get_mut(slot).ok_or(Error::Result)? =
                Some(next.get().to_string().into_bytes());
        }
        // User NULL assignments are SQL literals, never pending bind values.
        if bindings.iter().any(|v| v.is_none())
            || self.sql.bytes().filter(|b| *b == b'?').count() != bindings.len()
        {
            return Err(Error::Result);
        }
        Ok(bindings)
    }
}
pub(super) fn render(d: &WriteDescriptor) -> Option<Plan> {
    let target = format!("`{}`.`{}`", d.schema, d.table);
    let mut version = None;
    let (key, sql, mut bindings) = match d.kind {
        WriteKind::Insert => {
            if !d.equalities.is_empty() || d.increment.is_some() || d.compare_version.is_some() {
                return None;
            }
            let key = d
                .assignments
                .iter()
                .find(|(name, _)| *name == "id")
                .map(|(_, v)| v.clone())
                .unwrap_or_else(|| {
                    if d.generated_id {
                        Some(Vec::new())
                    } else {
                        None
                    }
                })?;
            let names = d
                .assignments
                .iter()
                .map(|(name, _)| format!("`{name}`"))
                .collect::<Vec<_>>()
                .join(", ");
            let slots = d
                .assignments
                .iter()
                .map(|(_, v)| if v.is_some() { "?" } else { "NULL" })
                .collect::<Vec<_>>()
                .join(", ");
            (
                key,
                format!("INSERT INTO {target} ({names}) VALUES ({slots})"),
                d.assignments
                    .iter()
                    .filter_map(|(_, v)| v.as_ref().map(|bytes| Some(bytes.clone())))
                    .collect::<Vec<_>>(),
            )
        }
        WriteKind::Update | WriteKind::Delete => {
            let compared_delete = d.compare_version.is_some_and(|column| {
                d.kind == WriteKind::Delete
                    && d.increment.is_none()
                    && d.assignments.is_empty()
                    && column != "id"
                    && d.columns.contains(&column)
                    && d.equalities.len() == 3
                    && d.equalities
                        .iter()
                        .all(|(_, value)| Id::parse(value).is_some())
                    && d.equalities
                        .iter()
                        .filter(|(name, _)| *name == column)
                        .count()
                        == 1
                    && d.equalities[1..]
                        .iter()
                        .filter(|(name, _)| *name != column)
                        .count()
                        == 1
                    && d.equalities[1..]
                        .iter()
                        .filter(|(name, _)| *name != column)
                        .all(|(owner, _)| *owner != "id" && d.columns.contains(owner))
            });
            if d.compare_version.is_some() && !compared_delete {
                return None;
            }
            let owned_scope = matches!(d.kind, WriteKind::Update | WriteKind::Delete)
                && d.increment.is_none()
                && d.equalities.len() == 2
                && d.equalities[1].0 != "id"
                && d.columns.contains(&d.equalities[1].0)
                && Id::parse(&d.equalities[0].1).is_some()
                && Id::parse(&d.equalities[1].1).is_some()
                && !d
                    .assignments
                    .iter()
                    .any(|(name, _)| *name == d.equalities[1].0);
            let owned_version = d.increment.is_some_and(|version| {
                d.kind == WriteKind::Update
                    && version != "id"
                    && d.equalities.len() == 3
                    && d.equalities
                        .iter()
                        .all(|(_, value)| Id::parse(value).is_some())
                    && d.equalities
                        .iter()
                        .filter(|(name, _)| *name == version)
                        .count()
                        == 1
                    && d.equalities[1..]
                        .iter()
                        .filter(|(name, _)| *name != version)
                        .count()
                        == 1
                    && d.equalities[1..]
                        .iter()
                        .filter(|(name, _)| *name != version)
                        .all(|(owner, _)| {
                            *owner != "id"
                                && d.columns.contains(owner)
                                && !d.assignments.iter().any(|(name, _)| name == owner)
                        })
            });
            if (!owned_scope
                && !compared_delete
                && !owned_version
                && d.equalities.len() != if d.increment.is_some() { 2 } else { 1 })
                || d.equalities[0].0 != "id"
                || d.assignments
                    .iter()
                    .any(|(name, _)| *name == "id" || Some(*name) == d.increment)
            {
                return None;
            }
            if let Some(column) = d.increment {
                let condition = d.equalities.iter().find(|(name, _)| *name == column)?;
                if d.kind != WriteKind::Update || column == "id" {
                    return None;
                }
                version = Some((
                    d.columns.iter().position(|n| *n == column)?,
                    Id::parse(&condition.1)?,
                    d.assignments.iter().filter(|(_, v)| v.is_some()).count(),
                ));
            }
            let predicate = d
                .equalities
                .iter()
                .map(|(name, _)| format!("`{name}` = ?"))
                .collect::<Vec<_>>()
                .join(" AND ");
            let sql = if d.kind == WriteKind::Delete {
                format!("DELETE FROM {target} WHERE {predicate}")
            } else {
                let mut fields = d
                    .assignments
                    .iter()
                    .map(|(name, value)| {
                        format!("`{name}` = {}", if value.is_some() { "?" } else { "NULL" })
                    })
                    .collect::<Vec<_>>();
                if let Some(column) = d.increment {
                    fields.push(format!("`{column}` = ?"));
                }
                format!(
                    "UPDATE {target} SET {} WHERE {predicate}",
                    fields.join(", ")
                )
            };
            (
                d.equalities[0].1.clone(),
                sql,
                d.assignments
                    .iter()
                    .filter_map(|(_, v)| v.as_ref().map(|bytes| Some(bytes.clone())))
                    .collect::<Vec<_>>(),
            )
        }
    };
    if d.kind != WriteKind::Insert {
        if version.is_some() {
            bindings.push(None);
        }
        bindings.extend(d.equalities.iter().map(|(_, v)| Some(v.clone())));
    }
    let columns = d
        .columns
        .iter()
        .map(|name| format!("`{name}`"))
        .collect::<Vec<_>>()
        .join(", ");
    let predicate = d
        .equalities
        .iter()
        .map(|(name, _)| format!("`{name}` = ?"))
        .collect::<Vec<_>>()
        .join(" AND ");
    Some(Plan {
        kind: d.kind,
        sql,
        bindings,
        read: format!("SELECT {columns} FROM {target} WHERE `id` = ? LIMIT 2 FOR UPDATE"),
        matched_read: format!(
            "SELECT {columns} FROM {target} WHERE {predicate} LIMIT 2 FOR UPDATE"
        ),
        predicates: d.equalities.iter().map(|(_, v)| Some(v.clone())).collect(),
        key,
        version,
    })
}

#[cfg(test)]
mod owned_scope_tests {
    use super::*;
    use pack_db::{model, BuildError};
    model! { struct Owned("owned") { id: Id, owner: Id, tenant: Id, value: Id } }
    fn id(n: i64) -> Id {
        Id::new(n).unwrap()
    }
    #[test]
    fn owned_update_preserves_every_bound_predicate() -> Result<(), BuildError> {
        let statement = Owned::update(Owned::id()?, &id(7))?
            .filter(Owned::owner()?, &id(9))?
            .set(Owned::value()?, &id(11))?
            .statement()?;
        let plan = render(statement.descriptor().unwrap()).unwrap();
        assert_eq!(
            plan.sql,
            "UPDATE `public`.`owned` SET `value` = ? WHERE `id` = ? AND `owner` = ?"
        );
        assert_eq!(plan.matched_read,"SELECT `id`, `owner`, `tenant`, `value` FROM `public`.`owned` WHERE `id` = ? AND `owner` = ? LIMIT 2 FOR UPDATE");
        assert!(plan.read.ends_with("WHERE `id` = ? LIMIT 2 FOR UPDATE"));
        assert_eq!(
            plan.predicates,
            vec![Some(b"7".to_vec()), Some(b"9".to_vec())]
        );
        assert_eq!(
            plan.mutation_bindings(&vec![]).unwrap(),
            vec![
                Some(b"11".to_vec()),
                Some(b"7".to_vec()),
                Some(b"9".to_vec())
            ]
        );
        Ok(())
    }
    #[test]
    fn rejects_reparent_and_extra_scope() -> Result<(), BuildError> {
        let reparent = Owned::update(Owned::id()?, &id(7))?
            .filter(Owned::owner()?, &id(9))?
            .set(Owned::owner()?, &id(8))?
            .statement()?;
        assert!(render(reparent.descriptor().unwrap()).is_none());
        let extra = Owned::update(Owned::id()?, &id(7))?
            .filter(Owned::owner()?, &id(9))?
            .filter(Owned::tenant()?, &id(3))?
            .set(Owned::value()?, &id(11))?
            .statement()?;
        assert!(render(extra.descriptor().unwrap()).is_none());
        let delete = Owned::delete(Owned::id()?, &id(7))?
            .filter(Owned::owner()?, &id(9))?
            .statement()?;
        let plan = render(delete.descriptor().unwrap()).unwrap();
        assert_eq!(
            plan.sql,
            "DELETE FROM `public`.`owned` WHERE `id` = ? AND `owner` = ?"
        );
        assert_eq!(
            plan.predicates,
            vec![Some(b"7".to_vec()), Some(b"9".to_vec())]
        );
        assert!(plan
            .matched_read
            .ends_with("WHERE `id` = ? AND `owner` = ? LIMIT 2 FOR UPDATE"));
        Ok(())
    }
    model! { struct Versioned("owned_versions") { id:Id,owner:Id,payload:Id,#[lock_version] version:Id } }
    #[test]
    fn scoped_version_keeps_all_predicates_in_both_orders() -> Result<(), BuildError> {
        for version_first in [false, true] {
            let change = Versioned::update(Versioned::id()?, &id(7))?;
            let change = if version_first {
                change
                    .expect_version(id(4))?
                    .filter(Versioned::owner()?, &id(9))?
            } else {
                change
                    .filter(Versioned::owner()?, &id(9))?
                    .expect_version(id(4))?
            };
            let statement = change.set(Versioned::payload()?, &id(12))?.statement()?;
            let plan = render(statement.descriptor().unwrap()).unwrap();
            let predicates = if version_first {
                "`id` = ? AND `version` = ? AND `owner` = ?"
            } else {
                "`id` = ? AND `owner` = ? AND `version` = ?"
            };
            assert!(plan.sql.ends_with(predicates));
            assert!(plan
                .matched_read
                .ends_with(&format!("{predicates} LIMIT 2 FOR UPDATE")));
            let before = vec![vec![
                Some(b"7".to_vec()),
                Some(b"9".to_vec()),
                Some(b"11".to_vec()),
                Some(b"4".to_vec()),
            ]];
            let mut expected = vec![Some(b"12".to_vec()), Some(b"5".to_vec())];
            expected.extend(plan.predicates.clone());
            assert_eq!(plan.mutation_bindings(&before).unwrap(), expected);
        }
        let bad = Versioned::update(Versioned::id()?, &id(7))?
            .filter(Versioned::owner()?, &id(9))?
            .expect_version(id(4))?
            .set(Versioned::owner()?, &id(8))?
            .statement()?;
        assert!(render(bad.descriptor().unwrap()).is_none());
        let extra = Versioned::update(Versioned::id()?, &id(7))?
            .filter(Versioned::owner()?, &id(9))?
            .filter(Versioned::payload()?, &id(11))?
            .expect_version(id(4))?
            .set(Versioned::payload()?, &id(12))?
            .statement()?;
        assert!(render(extra.descriptor().unwrap()).is_none());
        Ok(())
    }
    #[test]
    fn scoped_delete_compares_without_increment_even_at_max() -> Result<(), BuildError> {
        for first in [false, true] {
            let delete = Versioned::delete(Versioned::id()?, &id(7))?;
            let delete = if first {
                delete
                    .expect_version(id(i64::MAX))?
                    .filter(Versioned::owner()?, &id(9))?
            } else {
                delete
                    .filter(Versioned::owner()?, &id(9))?
                    .expect_version(id(i64::MAX))?
            };
            let statement = delete.statement()?;
            let descriptor = statement.descriptor().unwrap();
            assert_eq!(descriptor.increment, None);
            assert_eq!(descriptor.compare_version, Some("version"));
            let plan = render(descriptor).unwrap();
            assert!(plan.version.is_none());
            assert_eq!(plan.mutation_bindings(&vec![]).unwrap(), plan.predicates);
            let predicates = if first {
                "`id` = ? AND `version` = ? AND `owner` = ?"
            } else {
                "`id` = ? AND `owner` = ? AND `version` = ?"
            };
            assert_eq!(
                plan.sql,
                format!("DELETE FROM `public`.`owned_versions` WHERE {predicates}")
            );
            assert!(plan
                .matched_read
                .ends_with(&format!("{predicates} LIMIT 2 FOR UPDATE")));
        }
        let arbitrary = Versioned::delete(Versioned::id()?, &id(7))?
            .filter(Versioned::owner()?, &id(9))?
            .filter(Versioned::payload()?, &id(11))?
            .expect_version(id(1))?
            .statement()?;
        assert!(render(arbitrary.descriptor().unwrap()).is_none());
        let unowned = Versioned::delete(Versioned::id()?, &id(7))?
            .expect_version(id(1))?
            .statement()?;
        assert!(render(unowned.descriptor().unwrap()).is_none());
        Ok(())
    }
}
