//! The application owns its record shape and which fields a caller can set.
use pack_db::{
    Column, Database, Id, Model, PageLimit, Param, Postgres, Query, Row, RowError, Select, Session,
    Table, Text,
};

pub struct NewNote(Text);

impl NewNote {
    pub fn cast(bytes: &[u8]) -> Option<Self> {
        Text::parse(bytes, 256).ok().map(Self)
    }
}

pub struct Note {
    pub id: Id,
    pub body: Text,
}

impl Model for Note {
    fn from_row(fields: &[Option<Vec<u8>>]) -> Result<Self, RowError> {
        let row = Row::new(fields, 2)?;
        Ok(Self {
            id: row.id(0)?,
            body: row.text(1, 256)?,
        })
    }
}

/// The HTTP layer maps all storage failures to the same response.
pub struct StorageError;

impl Note {
    pub fn create(db: &Postgres<'_>, change: NewNote) -> Result<Self, StorageError> {
        db.transaction(|tx| {
            let mut rows = tx
                .fetch(Query::<Note>::one(
                    "INSERT INTO public.notes (body) VALUES ($1) RETURNING id, body",
                    &[Param::Text(change.0.as_bytes())],
                ))
                .map_err(|_| StorageError)?;
            let note = rows.pop().ok_or(StorageError)?;
            if note.body != change.0 {
                return Err(StorageError);
            }
            Ok(note)
        })
        .map_err(|_| StorageError)
    }

    pub fn find(db: &Postgres<'_>, id: Id) -> Result<Option<Self>, StorageError> {
        let table = Table::new("public", "notes", &["id", "body"]).map_err(|_| StorageError)?;
        let mut query = Select::<Note>::new(table, PageLimit::new(1).unwrap());
        let key = Column::new("id").map_err(|_| StorageError)?;
        query.eq(&key, &id).map_err(|_| StorageError)?;
        let note = db.optional(query).map_err(|_| StorageError)?;
        if note.as_ref().is_some_and(|row| row.id != id) {
            return Err(StorageError);
        }
        Ok(note)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_canonical_positive_identities() {
        assert_eq!(Id::parse(b"9223372036854775807"), Id::new(i64::MAX));
        assert_eq!(Id::parse(b"9223372036854775808"), None);
        assert_eq!(Id::parse(b"01"), None);
        assert_eq!(Id::parse(b"0"), None);
        assert_eq!(Id::parse(b"-2"), None);
    }

    #[test]
    fn validates_database_values_before_exposing_a_note() {
        let id = Some(b"7".to_vec());
        assert!(Note::from_row(std::slice::from_ref(&id)).is_err());
        assert!(Note::from_row(&[id.clone(), None]).is_err());
        assert!(Note::from_row(&[id.clone(), Some(b" ".to_vec())]).is_err());
        assert!(Note::from_row(&[None, Some(b"valid".to_vec())]).is_err());
        let note = Note::from_row(&[id, Some(b"  hello  ".to_vec())]).unwrap();
        assert_eq!(note.id.get(), 7);
        assert_eq!(note.body.as_bytes(), b"  hello  ");
    }
}
