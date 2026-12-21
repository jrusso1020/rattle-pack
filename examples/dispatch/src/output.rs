//! Responses are built from validated printable ASCII, fixed labels and numbers.
use crate::store::{Activity, Entry, Project, Ticket};
use pack_db::{ConstraintKind, FieldCode, FieldError};
use pack_frame::encode;

fn quote(bytes: &[u8]) -> String {
    let mut result = String::from("\"");
    for &byte in bytes {
        if byte == b'"' || byte == b'\\' {
            result.push('\\');
        }
        result.push(byte as char);
    }
    result.push('"');
    result
}

pub trait Json {
    fn json(&self) -> String;
}

impl Json for Project {
    fn json(&self) -> String {
        format!(
            "{{\"id\":{},\"name\":{}}}",
            self.id.get(),
            quote(self.name.as_bytes())
        )
    }
}

impl Json for Ticket {
    fn json(&self) -> String {
        format!("{{\"id\":{},\"project_id\":{},\"title\":{},\"priority\":{},\"status\":{},\"version\":{},\"public_id\":\"{}\"}}",
            self.id.get(),
            self.project.get(),
            quote(self.title.as_bytes()),
            quote(self.priority.as_str().as_bytes()),
            quote(self.status.as_str().as_bytes()),
            self.version.get(),
            self.public_id
        )
    }
}

impl Json for Activity {
    fn json(&self) -> String {
        let time = match self.occurred_at {
            Some(at) => format!("\"{at}\""),
            None => String::from("null"),
        };
        format!(
            "{{\"ticket_id\":{},\"version\":{},\"status\":{},\"occurred_at\":{time}}}",
            self.ticket.get(),
            self.version.get(),
            quote(self.status.as_str().as_bytes())
        )
    }
}

impl Json for FieldError {
    fn json(&self) -> String {
        let code = match self.code {
            FieldCode::NotIncluded => "invalid_value",
            FieldCode::Constraint(ConstraintKind::Unique) => "taken",
            FieldCode::Constraint(ConstraintKind::ForeignKey) => "missing_reference",
            FieldCode::Constraint(ConstraintKind::Exclusion) => "conflict",
            FieldCode::Constraint(ConstraintKind::Check) => "invalid_value",
            other => other.key(),
        };
        format!("{{\"field\":\"{}\",\"code\":\"{}\"}}", self.field, code)
    }
}

pub fn list<T: Json>(items: &[T]) -> String {
    let mut out = String::from("[");
    for item in items {
        if out.len() > 1 {
            out.push(',');
        }
        out.push_str(&item.json());
    }
    out.push(']');
    out
}

pub fn frames(events: &[Activity]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for event in events {
        let bytes = encode(event.json().as_bytes(), 128).ok()?;
        out.extend_from_slice(&bytes);
    }
    Some(out)
}

impl Json for Entry {
    fn json(&self) -> String {
        format!(
            "{{\"ticket\":{},\"project\":{}}}",
            self.ticket.json(),
            self.project.json()
        )
    }
}
