//! Small form decoder. Field names are literal, only values are escaped.
use pack_model::{Changeset, FieldCode, FieldError, Id, Text};

pub struct NewTicket {
    pub title: Text,
    pub priority: Text,
}

pub struct Move {
    pub version: Id,
    pub status: Text,
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn decode(value: &[u8]) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut rest = value;
    while let Some((&byte, tail)) = rest.split_first() {
        rest = tail;
        if byte == b'%' {
            if rest.len() < 2 {
                return None;
            }
            bytes.push(hex(rest[0])? * 16 + hex(rest[1])?);
            rest = &rest[2..];
        } else {
            bytes.push(if byte == b'+' { b' ' } else { byte });
        }
    }
    Some(bytes)
}

fn invalid(field: &'static str, code: FieldCode) -> FieldError {
    FieldError { field, code }
}

type Fields = Vec<(&'static str, Vec<u8>)>;

fn fields(body: &[u8], allowed: &[&'static str]) -> Changeset<Fields> {
    let mut result: Fields = Vec::new();
    if body.is_empty() {
        return Ok(result);
    }
    for pair in body.split(|b| *b == b'&') {
        let mut parts = pair.splitn(2, |b| *b == b'=');
        let name = parts.next().unwrap_or_default();
        let bad = || vec![invalid("form", FieldCode::InvalidValue)];
        let field = allowed
            .iter()
            .find(|key| key.as_bytes() == name)
            .ok_or_else(bad)?;
        if result.iter().any(|(key, _)| key == field) {
            return Err(vec![invalid(field, FieldCode::InvalidValue)]);
        }
        let value = parts.next().and_then(decode).ok_or_else(bad)?;
        result.push((field, value));
    }
    Ok(result)
}

fn value<'a>(form: &'a Fields, field: &'static str) -> Result<&'a [u8], FieldError> {
    for (key, bytes) in form {
        if *key == field {
            return Ok(bytes);
        }
    }
    Err(invalid(field, FieldCode::Required))
}

fn text(form: &Fields, field: &'static str, max: u16) -> Result<Text, FieldError> {
    Text::parse(value(form, field)?, max).map_err(|code| invalid(field, code))
}

pub fn project(body: &[u8]) -> Changeset<Text> {
    let form = fields(body, &["name"])?;
    text(&form, "name", 64).map_err(|e| vec![e])
}

fn combine<A, B>(a: Result<A, FieldError>, b: Result<B, FieldError>) -> Changeset<(A, B)> {
    match (a, b) {
        (Ok(left), Ok(right)) => Ok((left, right)),
        (Err(left), Err(right)) => Err(vec![left, right]),
        (Err(error), _) | (_, Err(error)) => Err(vec![error]),
    }
}

pub fn valid_priority(p: &Text) -> bool {
    matches!(p.as_bytes(), b"normal" | b"high")
}

pub fn valid_status(s: &Text) -> bool {
    matches!(s.as_bytes(), b"open" | b"doing" | b"done")
}

pub fn ticket(body: &[u8]) -> Changeset<NewTicket> {
    let form = fields(body, &["title", "priority"])?;
    let priority = text(&form, "priority", 6).and_then(|p| {
        if valid_priority(&p) {
            Ok(p)
        } else {
            Err(invalid("priority", FieldCode::InvalidValue))
        }
    });
    let (title, priority) = combine(text(&form, "title", 128), priority)?;
    Ok(NewTicket { title, priority })
}

pub fn movement(body: &[u8]) -> Changeset<Move> {
    let form = fields(body, &["version", "status"])?;
    let version = value(&form, "version")
        .and_then(|v| Id::parse(v).ok_or_else(|| invalid("version", FieldCode::InvalidId)));
    let status = text(&form, "status", 5).and_then(|s| {
        if valid_status(&s) {
            Ok(s)
        } else {
            Err(invalid("status", FieldCode::InvalidValue))
        }
    });
    let (version, status) = combine(version, status)?;
    Ok(Move { version, status })
}

#[derive(Default)]
pub struct Filters {
    pub after: Option<Id>,
    pub status: Option<Text>,
    pub priority: Option<Text>,
}

pub fn filters(query: Option<&[u8]>, tickets: bool) -> Option<Filters> {
    let mut result = Filters::default();
    if let Some(bytes) = query {
        if bytes.is_empty() {
            return None;
        }
        for (key, raw) in fields(bytes, &["after", "status", "priority"]).ok()? {
            match key {
                "after" => result.after = Some(Id::parse(&raw)?),
                "status" if tickets => {
                    result.status = Some(Text::parse(&raw, 5).ok().filter(valid_status)?)
                }
                "priority" if tickets => {
                    result.priority = Some(Text::parse(&raw, 6).ok().filter(valid_priority)?)
                }
                _ => return None,
            }
        }
    }
    Some(result)
}
