//! Form fields and typed JSON ticket moves.
use crate::store::{Priority, Project, Ticket, TicketStatus};
use pack_db::{
    cast, embed, Changeset, EmbedSegment, Embedded, FieldCode, FieldError, Id, Params, Text,
};

pub struct NewTicket {
    pub title: Text,
    pub priority: Priority,
}

pub struct Move {
    pub version: Id,
    pub status: TicketStatus,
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

type Fields<'a> = Vec<(&'a [u8], Vec<u8>)>;

fn fields(body: &[u8]) -> Changeset<Fields<'_>> {
    let mut result = Vec::new();
    if !body.is_empty() {
        for pair in body.split(|b| *b == b'&') {
            let mut parts = pair.splitn(2, |b| *b == b'=');
            let name = parts.next().unwrap_or_default();
            let value = parts.next().and_then(decode).ok_or_else(|| {
                vec![FieldError {
                    field: "form",
                    code: FieldCode::InvalidValue,
                }]
            })?;
            result.push((name, value));
        }
    }
    Ok(result)
}

pub fn project(body: &[u8]) -> Changeset<Text> {
    cast!(Project { name }, &fields(body)? => name)
}

pub fn ticket(body: &[u8]) -> Changeset<NewTicket> {
    cast!(Ticket { title, priority }, &fields(body)? => NewTicket { title, priority })
}

embed! {
    struct JsonMove {
        version: Id,
        status: String,
    }
}

fn json_move(body: &[u8]) -> Changeset<Move> {
    let invalid = |field| {
        vec![FieldError {
            field,
            code: FieldCode::InvalidValue,
        }]
    };
    // JSONB collapses duplicate keys. This particular object has exactly two
    // scalars and neither key nor any valid value can contain a comma.
    if body.iter().filter(|&&byte| byte == b',').count() > 1 {
        return Err(invalid("json"));
    }
    let input = Embedded::<JsonMove>::parse(body)
        .map_err(|error| {
            let field = match error.path.first() {
                Some(EmbedSegment::Field(name)) => *name,
                _ => "json",
            };
            vec![FieldError {
                field,
                code: error.code,
            }]
        })?
        .into_inner();
    let status = TicketStatus::from_label(&input.status).ok_or_else(|| invalid("status"))?;
    Ok(Move {
        version: input.version,
        status,
    })
}

pub fn movement(body: &[u8]) -> Changeset<Move> {
    // RequestParser enforces the 1024-byte limit. Its request view has no headers.
    let first = body
        .iter()
        .find(|&&b| !matches!(b, b' ' | b'\n' | b'\r' | b'\t'));
    if first == Some(&b'{') {
        return json_move(body);
    }
    cast!(Ticket { version, status }, &fields(body)? => Move { version, status })
}

pub enum Scope {
    Projects,
    Preview,
    Tickets,
    Cursor,
}

#[derive(Debug, PartialEq, Eq)]
pub enum TicketFilter {
    Any,
    None,
    Focus,
    EverDone,
}

#[derive(Default)]
pub struct Filters {
    pub tickets: Option<TicketFilter>,
    pub after: Option<Id>,
    pub resume: Option<(Id, Id)>,
    pub focus: bool,
    pub title_contains: Option<Text>,
    pub status: Option<TicketStatus>,
    pub priority: Option<Priority>,
}

pub fn filters(query: Option<&[u8]>, scope: Scope) -> Option<Filters> {
    let Some(bytes) = query else {
        return Some(Filters::default());
    };
    if bytes.is_empty() {
        return None;
    }
    let allowed: &[&str] = match scope {
        Scope::Preview => &["after", "project", "after_ticket"],
        Scope::Projects => &["after", "tickets"],
        Scope::Tickets => &["after", "status", "priority", "q", "view"],
        Scope::Cursor => &["after"],
    };
    let pairs = fields(bytes).ok()?;
    let params = Params::new(&pairs, allowed).ok()?;
    let after = match params.get("after") {
        Some(raw) => Some(Id::parse(raw)?),
        None => None,
    };
    Some(Filters {
        after,
        resume: match (params.get("project"), params.get("after_ticket")) {
            (None, None) => None,
            (Some(p), Some(t)) => Some((Id::parse(p)?, Id::parse(t)?)),
            _ => return None,
        },
        tickets: match params.get("tickets") {
            None => None,
            Some(b"any") => Some(TicketFilter::Any),
            Some(b"none") => Some(TicketFilter::None),
            Some(b"focus") => Some(TicketFilter::Focus),
            Some(b"ever_done") => Some(TicketFilter::EverDone),
            _ => return None,
        },
        focus: match params.get("view") {
            None => false,
            Some(b"focus") => true,
            _ => return None,
        },
        title_contains: match params.get("q") {
            Some(raw) => Some(Ticket::title().ok()?.cast(raw).ok()?),
            None => None,
        },
        status: params.optional(Ticket::status().ok()?).ok()?,
        priority: params.optional(Ticket::priority().ok()?).ok()?,
    })
}
