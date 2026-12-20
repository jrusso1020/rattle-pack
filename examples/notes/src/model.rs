//! Application types and SQL stay on the consumer side of the library boundary.
use pack_repo::{Error, LocalRepo, Row};

pub struct Changeset(Vec<u8>);

impl Changeset {
    pub fn cast(bytes: Vec<u8>) -> Option<Self> {
        if bytes.len() > 256 {
            return None;
        }
        let mut nonblank = false;
        for &byte in &bytes {
            if !(32..=126).contains(&byte) {
                return None;
            }
            if byte != b' ' {
                nonblank = true;
            }
        }
        if nonblank {
            Some(Self(bytes))
        } else {
            None
        }
    }
}

pub struct Note {
    pub id: i64,
    pub body: Vec<u8>,
}

pub fn parse_id(bytes: &[u8]) -> Option<i64> {
    if bytes.is_empty() || bytes.len() > 19 || bytes[0] == b'0' {
        return None;
    }
    let mut id = 0i64;
    for &byte in bytes {
        if !byte.is_ascii_digit() {
            return None;
        }
        id = id.checked_mul(10)?.checked_add(i64::from(byte - b'0'))?;
    }
    Some(id)
}

impl Note {
    fn from_row(mut row: Row) -> Result<Self, Error> {
        if row.len() != 2 {
            return Err(Error::Protocol);
        }
        let body = row.pop().flatten().ok_or(Error::Protocol)?;
        let raw = row.pop().flatten().ok_or(Error::Protocol)?;
        let id = parse_id(&raw).ok_or(Error::Protocol)?;
        let valid = Changeset::cast(body).ok_or(Error::Protocol)?;
        Ok(Self { id, body: valid.0 })
    }

    pub fn create(repo: &LocalRepo<'_>, change: Changeset) -> Result<Self, Error> {
        let row = repo
            .query_one(
                "INSERT INTO public.notes (body) VALUES ($1) RETURNING id, body",
                &[change.0.as_slice()],
            )?
            .ok_or(Error::Protocol)?;
        let note = Self::from_row(row)?;
        if note.body != change.0 {
            return Err(Error::Protocol);
        }
        Ok(note)
    }

    pub fn find(repo: &LocalRepo<'_>, id: i64) -> Result<Option<Self>, Error> {
        let param = id.to_string();
        match repo.query_one(
            "SELECT id, body FROM public.notes WHERE id = $1",
            &[param.as_bytes()],
        )? {
            None => Ok(None),
            Some(row) => {
                let note = Self::from_row(row)?;
                if note.id != id {
                    return Err(Error::Protocol);
                }
                Ok(Some(note))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_canonical_positive_identities() {
        assert_eq!(parse_id(b"9223372036854775807"), Some(i64::MAX));
        assert_eq!(parse_id(b"9223372036854775808"), None);
        assert_eq!(parse_id(b"01"), None);
        assert_eq!(parse_id(b"0"), None);
        assert_eq!(parse_id(b"-2"), None);
    }

    #[test]
    fn validates_database_values_before_exposing_a_note() {
        let id = Some(b"7".to_vec());
        assert!(Note::from_row(vec![id.clone()]).is_err());
        assert!(Note::from_row(vec![id.clone(), None]).is_err());
        assert!(Note::from_row(vec![id.clone(), Some(b" ".to_vec())]).is_err());
        assert!(Note::from_row(vec![None, Some(b"valid".to_vec())]).is_err());
        let note = Note::from_row(vec![id, Some(b"  hello  ".to_vec())]).unwrap();
        assert_eq!(note.id, 7);
        assert_eq!(note.body, b"  hello  ");
    }
}
