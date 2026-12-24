//! The application owns its record shape and which fields a caller can set.
use pack_db::postgres::{Error, PgTransaction};
use pack_db::{
    associations, model, BindValue, BuildError, CastValue, CustomField, Database, FieldCode,
    GroupedRows, Id, Order, PageLimit, PlanError, Postgres, Select, Session, Text, Timestamp,
    TransactionError, Uuid, WithChildren, WriteError, WriteSession,
};

/// Every current and historical body must satisfy the same storage contract.
#[derive(PartialEq, Eq)]
pub struct NoteBody(Text);

impl NoteBody {
    pub fn as_bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.0.into_bytes()
    }
}

impl CastValue for NoteBody {
    fn cast_bytes(bytes: &[u8]) -> Result<Self, FieldCode> {
        Text::parse(bytes, 256).map(Self)
    }
}

impl BindValue for NoteBody {
    fn to_bind_bytes(&self) -> Vec<u8> {
        self.0.to_bind_bytes()
    }
}

impl CustomField for NoteBody {}

model! {
    pub struct Note("notes") {
        #[generated]
        pub id: Id,
        pub body: NoteBody,
        pub version: Id,
        #[generated]
        pub created_at: Timestamp,
        #[generated]
        pub public_id: Uuid,
    }
    keys {
        pub identity(id);
        pub public_key(public_id: Uuid);
    }
}

model! {
    pub struct Revision("note_revisions") {
        #[insert_only]
        pub note: Id => "note_id",
        pub version: Id,
        pub body: NoteBody,
    }
    keys { pub identity(note, version); }
}

associations! {
    pub has_many Note::revisions(id) => Revision::owner(note);
}

pub enum History {
    Any,
    Edited,
    Missing,
}

pub struct NewNote(NoteBody);

impl NewNote {
    pub fn cast(bytes: &[u8]) -> Option<Self> {
        Note::body().ok()?.cast(bytes).ok().map(Self)
    }
}

pub enum StorageError {
    Missing,
    Conflict,
    Failure,
}

impl From<BuildError> for StorageError {
    fn from(_: BuildError) -> Self {
        Self::Failure
    }
}

impl From<WriteError<Error>> for StorageError {
    fn from(_: WriteError<Error>) -> Self {
        Self::Failure
    }
}

fn write_note(
    db: &Postgres<'_>,
    name: &'static str,
    write: impl FnOnce(&mut PgTransaction) -> Result<Note, StorageError>,
) -> Result<Note, StorageError> {
    db.plan(name, write)
        .tap("append_revision", |tx, note| note.record(tx))
        .run()
        .map_err(|failure| match failure {
            TransactionError::Operation(PlanError::Step { name: step, error }) if step == name => {
                error
            }
            _ => StorageError::Failure,
        })
}

impl Note {
    fn record(&self, tx: &mut PgTransaction) -> Result<(), StorageError> {
        let identity = Revision::identity()?;
        let insert = Self::revisions()?
            .insert_with_key(self, &identity, self.version)?
            .set(Revision::body()?, &self.body)?;
        let revision = tx.insert(insert)?.ok_or(StorageError::Failure)?;
        if identity.value(&revision)? != (self.id, self.version) || revision.body != self.body {
            return Err(StorageError::Failure);
        }
        Ok(())
    }

    pub fn create(db: &Postgres<'_>, change: NewNote) -> Result<Self, StorageError> {
        write_note(db, "create_note", |tx| {
            let insert = Self::insert()?.set(Self::body()?, &change.0)?;
            let note = tx.insert(insert)?.ok_or(StorageError::Failure)?;
            if note.body != change.0 || note.version.get() != 1 {
                return Err(StorageError::Failure);
            }
            Ok(note)
        })
    }

    pub fn revise(
        db: &Postgres<'_>,
        id: Id,
        expected: Id,
        change: NewNote,
    ) -> Result<Self, StorageError> {
        write_note(db, "revise_note", |tx| {
            let update = Self::identity()?
                .update(id)?
                .optimistic_lock(Self::version()?, expected)?
                .set(Self::body()?, &change.0)?;
            let Some(note) = tx.update(update)? else {
                let found = tx
                    .exists(Self::by_id(id)?)
                    .map_err(|_| StorageError::Failure)?;
                return Err(if !found {
                    StorageError::Missing
                } else {
                    StorageError::Conflict
                });
            };
            if note.id != id
                || note.body != change.0
                || Some(note.version.get()) != expected.get().checked_add(1)
            {
                return Err(StorageError::Failure);
            }
            Ok(note)
        })
    }

    fn by_id(id: Id) -> Result<Select<Self>, BuildError> {
        Self::identity()?.select(id)
    }

    pub fn identifier(db: &Postgres<'_>, id: Id) -> Result<Option<Uuid>, StorageError> {
        db.pluck_one(Self::by_id(id)?, Self::public_id()?)
            .map_err(|_| StorageError::Failure)
    }

    pub fn by_public_id(db: &Postgres<'_>, key: Uuid) -> Result<Option<NoteBody>, StorageError> {
        let query = Self::public_key()?.select(key)?;
        let row = db
            .pluck_one(query, (Self::public_id()?, Self::body()?))
            .map_err(|_| StorageError::Failure)?;
        match row {
            Some((actual, body)) if actual == key => Ok(Some(body)),
            Some(_) => Err(StorageError::Failure),
            None => Ok(None),
        }
    }

    pub fn creation_time(db: &Postgres<'_>, id: Id) -> Result<Option<Timestamp>, StorageError> {
        db.pluck_one(Self::by_id(id)?, Self::created_at()?)
            .map_err(|_| StorageError::Failure)
    }

    pub fn read_body(db: &Postgres<'_>, id: Id) -> Result<Option<NoteBody>, StorageError> {
        let row = db
            .pluck_one(Self::by_id(id)?, (Self::id()?, Self::body()?))
            .map_err(|_| StorageError::Failure)?;
        match row {
            Some((key, body)) if key == id => Ok(Some(body)),
            Some(_) => Err(StorageError::Failure),
            None => Ok(None),
        }
    }

    pub fn recent_revisions(
        db: &Postgres<'_>,
        after: Option<Id>,
        resume: Option<(Id, Id)>,
    ) -> Result<Vec<WithChildren<Id, Id>>, StorageError> {
        let mut page = Self::select(PageLimit::new(10).unwrap())?
            .page_by(Self::id()?, Order::Asc, after)?
            .join_per_parent(
                Self::revisions()?,
                Revision::select(PageLimit::new(2).unwrap())?,
                Revision::version()?,
                Order::Desc,
            )?;
        if let Some((note, version)) = resume {
            page.after(note, version)?;
        }
        db.all(page.select(Self::id()?, Revision::version()?)?)
            .map_err(|_| StorageError::Failure)
    }

    pub fn revision_summary(
        db: &Postgres<'_>,
        after: Option<Id>,
    ) -> Result<GroupedRows<Id, (u64, Option<Id>)>, StorageError> {
        let groups = Self::select(PageLimit::new(10).unwrap())?
            .page_by(Self::id()?, Order::Asc, after)?
            .left_join(Self::revisions()?)?
            .group_by(Self::id()?)?;
        db.grouped(
            groups,
            (Revision::note()?.count(), Revision::version()?.max()),
        )
        .map_err(|_| StorageError::Failure)
    }

    pub fn history_ids(
        db: &Postgres<'_>,
        history: History,
        after: Option<Id>,
    ) -> Result<Vec<Id>, StorageError> {
        let mut notes =
            Self::select(PageLimit::new(10).unwrap())?.page_by(Self::id()?, Order::Asc, after)?;
        let revisions = Self::revisions()?;
        notes.filter(match history {
            History::Any => revisions.exists()?,
            History::Edited => {
                revisions.exists_where(Revision::version()?.gt(&Id::new(1).unwrap()))?
            }
            History::Missing => revisions.missing()?,
        })?;
        db.pluck(notes, Self::id()?)
            .map_err(|_| StorageError::Failure)
    }

    /// The two version predicates each select at most one revision per note.
    pub fn compare(
        db: &Postgres<'_>,
        id: Id,
        from: Id,
        to: Id,
    ) -> Result<Option<[Option<NoteBody>; 2]>, StorageError> {
        let source = Self::by_id(id)?;
        let mut before = source.left_join(Self::revisions()?)?;
        before.on(Revision::version()?.eq(&from))?;
        let mut both = before.left_join_from_source(Self::revisions()?)?;
        both.on(Revision::version()?.eq(&to))?;
        let fields = || Ok::<_, BuildError>((Revision::version()?, Revision::body()?));
        let query = both.select((Self::id()?, fields()?), fields()?)?;
        let mut rows = db.all(query).map_err(|_| StorageError::Failure)?;
        let Some(((note, old), new)) = rows.pop() else {
            return Ok(None);
        };
        if note != id || !rows.is_empty() {
            return Err(StorageError::Failure);
        }
        let body = |entry: Option<(Id, NoteBody)>, version| match entry {
            Some((found, text)) if found == version => Ok(Some(text)),
            Some(_) => Err(StorageError::Failure),
            None => Ok(None),
        };
        Ok(Some([body(old, from)?, body(new, to)?]))
    }

    pub fn history(db: &Postgres<'_>, id: Id) -> Result<Option<Vec<Revision>>, StorageError> {
        let mut note = Self::by_id(id)?;
        note.with_limit(PageLimit::new(10).unwrap());
        let mut query = note.left_join(Self::revisions()?)?;
        query.order_by(&Revision::version()?, Order::Desc)?;
        let fields = query.select(Self::id()?, (Revision::version()?, Revision::body()?))?;
        let rows = db.all(fields).map_err(|_| StorageError::Failure)?;
        if rows.is_empty() {
            return Ok(None);
        }
        let mut history = Vec::new();
        for (note, revision) in rows {
            if note != id {
                return Err(StorageError::Failure);
            }
            if let Some((version, body)) = revision {
                history.push(Revision {
                    note,
                    version,
                    body,
                });
            }
        }
        Ok(Some(history))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pack_db::Model;

    #[test]
    fn writes_respect_database_defaults_and_revision_ownership() -> Result<(), BuildError> {
        let id = Id::new(1).unwrap();
        assert_eq!(
            Note::insert()?.set(Note::id()?, &id).err(),
            Some(BuildError::ReadOnly { column: "id" })
        );
        assert_eq!(
            Note::public_key()?.insert(Uuid::from_bytes([0; 16])).err(),
            Some(BuildError::ReadOnly {
                column: "public_id"
            })
        );
        let edit = Note::update(Note::id()?, &id)?;
        assert_eq!(
            edit.set(Note::public_id()?, &Uuid::from_bytes([0; 16]))
                .err(),
            Some(BuildError::ReadOnly {
                column: "public_id"
            })
        );
        assert_eq!(
            Revision::update(Revision::version()?, &id)?
                .set(Revision::note()?, &id)
                .err(),
            Some(BuildError::ReadOnly { column: "note_id" })
        );
        Ok(())
    }

    #[test]
    fn note_and_revision_share_one_body_type() -> Result<(), BuildError> {
        let full = [b'x'; 256];
        let input = NewNote::cast(&full).unwrap();
        let revision = Revision::body()?.cast(&full).unwrap();
        assert!(input.0 == revision);
        assert_eq!(revision.to_bind_bytes(), full);
        for invalid in [b"".as_slice(), b" ", b"bad\n", &[b'x'; 257]] {
            assert!(NewNote::cast(invalid).is_none());
            assert!(Revision::body()?.cast(invalid).is_err());
            assert!(Revision::from_row(&[
                Some(vec![b'1']),
                Some(vec![b'1']),
                Some(invalid.to_vec())
            ])
            .is_err());
        }
        Ok(())
    }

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
        let time = Some(b"2024-02-29 13:15:00+05:45".to_vec());
        let uuid = Some(b"00112233-4455-6677-8899-aabbccddeeff".to_vec());
        let row = [id.clone(), Some(b"  hello  ".to_vec()), id, time, uuid];
        for i in 0..row.len() {
            let mut invalid = row.clone();
            invalid[i] = None;
            assert!(Note::from_row(&invalid).is_err());
        }
        let mut blank = row.clone();
        blank[1] = Some(b" ".to_vec());
        assert!(Note::from_row(&blank).is_err());
        let note = Note::from_row(&row).unwrap();
        assert_eq!(
            note.public_id.to_string(),
            "00112233-4455-6677-8899-aabbccddeeff"
        );
        assert_eq!(note.created_at.to_string(), "2024-02-29T07:30:00.000000Z");
        assert_eq!(note.id.get(), 7);
        assert_eq!(note.body.as_bytes(), b"  hello  ");
    }
}
