//! MySQL-only renderer/result plan. Shared metadata contains no MySQL SQL.
use pack_db::{WriteDescriptor, WriteKind};
pub(super) struct Plan {
    pub kind: WriteKind,
    pub sql: String,
    pub bindings: Vec<Option<Vec<u8>>>,
    pub read: String,
    pub key: Vec<u8>,
}
pub(super) fn render(d: &WriteDescriptor) -> Option<Plan> {
    let target = format!("`{}`.`{}`", d.schema, d.table);
    let (key, sql, mut bindings) = match d.kind {
        WriteKind::Insert => {
            if !d.equalities.is_empty() {
                return None;
            }
            let key = d
                .assignments
                .iter()
                .find(|(name, _)| *name == "id")?
                .1
                .clone()?;
            let names = d
                .assignments
                .iter()
                .map(|(name, _)| format!("`{name}`"))
                .collect::<Vec<_>>()
                .join(", ");
            let slots = vec!["?"; d.assignments.len()].join(", ");
            (
                key,
                format!("INSERT INTO {target} ({names}) VALUES ({slots})"),
                d.assignments
                    .iter()
                    .map(|(_, v)| v.clone())
                    .collect::<Vec<_>>(),
            )
        }
        WriteKind::Update | WriteKind::Delete => {
            if d.equalities.len() != 1
                || d.equalities[0].0 != "id"
                || d.assignments.iter().any(|(name, _)| *name == "id")
            {
                return None;
            }
            let key = d.equalities[0].1.clone();
            let sql = if d.kind == WriteKind::Delete {
                format!("DELETE FROM {target} WHERE `id` = ?")
            } else {
                let assignments = d
                    .assignments
                    .iter()
                    .map(|(name, _)| format!("`{name}` = ?"))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("UPDATE {target} SET {assignments} WHERE `id` = ?")
            };
            (
                key,
                sql,
                d.assignments
                    .iter()
                    .map(|(_, v)| v.clone())
                    .collect::<Vec<_>>(),
            )
        }
    };
    if d.kind != WriteKind::Insert {
        bindings.push(Some(key.clone()))
    }
    let columns = d
        .columns
        .iter()
        .map(|name| format!("`{name}`"))
        .collect::<Vec<_>>()
        .join(", ");
    Some(Plan {
        kind: d.kind,
        sql,
        bindings,
        read: format!("SELECT {columns} FROM {target} WHERE `id` = ? LIMIT 2 FOR UPDATE"),
        key,
    })
}
