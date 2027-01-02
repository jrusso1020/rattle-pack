//! Read-only structural metadata for the plain validated write subset.
//! SQL rendering and backend result retrieval are deliberately not represented here.
use super::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteKind {
    Insert,
    Update,
    Delete,
}
/// A view of builder-validated names, values and equality scope. It is not SQL.
/// Absence means a statement uses options not described by this plain subset.
pub struct WriteDescriptor {
    pub kind: WriteKind,
    pub generated_id: bool,
    pub schema: &'static str,
    pub table: &'static str,
    pub columns: &'static [&'static str],
    pub transport_assignments: Vec<(&'static str, super::super::TransportValue)>,
    pub transport_equalities: Vec<(&'static str, super::super::TransportValue)>,
    pub result_formats: Vec<super::super::TransportKind>,
    pub assignments: Vec<(&'static str, Option<Vec<u8>>)>,
    /// Validated compare-and-increment column for a guarded update.
    pub increment: Option<&'static str>,
    /// Validated compare-only lock column for a guarded deletion.
    pub compare_version: Option<&'static str>,
    pub equalities: Vec<(&'static str, Vec<u8>)>,
}
fn base<M: Model, A: WriteAction>(
    w: &Write<M, A>,
    kind: WriteKind,
    equalities: Vec<(Name, Vec<u8>)>,
) -> WriteDescriptor {
    WriteDescriptor {
        kind,
        generated_id: M::generated_id() == Some("id")
            && matches!(M::lock_column(), Ok(column) if column.map(|c|c.name) != Some("id")),
        schema: w.table.schema,
        table: w.table.name,
        columns: w.table.columns,
        assignments: w.fields.clone(),
        transport_assignments: w.transport_fields.clone(),
        transport_equalities: w.transport_conditions.clone(),
        result_formats: w
            .table
            .columns
            .iter()
            .map(|name| M::field_transport_kind(name))
            .collect(),
        increment: None,
        compare_version: None,
        equalities,
    }
}
pub(super) fn insert<M: Model>(w: &Insert<M>) -> Option<WriteDescriptor> {
    if w.action.defaults
        || w.action.conflict.is_some()
        || w.action.source.is_some()
        || w.table.updated_at.is_some()
    {
        return None;
    }
    Some(base(w, WriteKind::Insert, Vec::new()))
}
pub(super) fn existing<M: Model>(w: &Update<M>, kind: WriteKind) -> Option<WriteDescriptor> {
    if !w.action.guards.is_empty() || !w.action.resets.is_empty() || w.table.updated_at.is_some() {
        return None;
    }
    let mut descriptor = base(w, kind, w.action.conditions.clone());
    if kind == WriteKind::Delete {
        descriptor.compare_version = w.action.lock;
    } else {
        descriptor.increment = w.action.lock;
    }
    Some(descriptor)
}
