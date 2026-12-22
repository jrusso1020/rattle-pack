//! Run against the disposable Notes schema via scripts/showcase notes.
use pack_db::postgres::{Constraint, Error, Postgres, QueryKind, QueryLog, QueryOutcome};
use pack_db::{
    associations, model, BuildError, CallbackError, Database, FetchError, Id, Insert, Isolation,
    PageLimit, Param, PlanError, Query, SavepointError, Select, Session, Text, Timestamp,
    TransactionError, Uuid, WriteError, WriteSession,
};

model! {
    pub struct Note("notes") {
        #[generated]
        pub id: Id,
        pub body: Text(256),
        pub version: Id,
        #[generated]
        pub created_at: Timestamp,
        #[generated]
        pub public_id: Uuid,
    }
}

model! {
    pub struct Revision("note_revisions") {
        #[insert_only]
        pub note: Id => "note_id",
        pub version: Id,
        pub body: Text(256),
    }
}

associations! { pub has_many Note::revisions(id) => Revision::owner(note); }

fn by_id(id: Id) -> Select<Note> {
    let mut query = Note::select(PageLimit::new(1).unwrap()).unwrap();
    query.eq(&Note::id().unwrap(), &id).unwrap();
    query
}

fn revision(note: &Note) -> Result<Insert<Revision>, BuildError> {
    Note::revisions()?
        .insert(note)?
        .set(Revision::version()?, &note.version)?
        .set(Revision::body()?, &note.body)
}

// A duplicate revision must undo both successful inserts on this connection.
fn named_rollback(db: &Postgres<'_>) {
    let body = Text::parse(b"Named rollback", 256).unwrap();
    let create = || {
        db.plan("create_note", |tx| {
            let insert = Note::insert()?.set(Note::body()?, &body)?;
            let note = tx.insert(insert)?.expect("plain insert returns a note");
            Ok::<_, WriteError<Error>>(note)
        })
        .tap("append_revision", |tx, note| {
            let saved = tx.insert(revision(note)?)?.expect("first revision");
            assert_eq!(saved.note, note.id);
            Ok(())
        })
    };

    // Run the successful plan with a real child row, then discard both.
    let trial = create().sandbox().unwrap();
    assert!(!db.exists(by_id(trial.id)).unwrap());
    let plan = create().then("duplicate_revision", |tx, note| tx.insert(revision(&note)?));

    assert_eq!(
        plan.names(),
        ["create_note", "append_revision", "duplicate_revision"]
    );
    let failed = plan.run_at(Isolation::RepeatableRead);
    assert!(matches!(
        failed,
        Err(TransactionError::Operation(PlanError::Step {
            name: "duplicate_revision",
            error: WriteError::Adapter(Error::Constraint(error)),
        })) if error.kind == Constraint::Unique
            && error.matches("public", "note_revisions", "note_revisions_pkey")
    ));
    let mut notes = Note::select(PageLimit::new(1).unwrap()).unwrap();
    notes.eq(&Note::body().unwrap(), &body).unwrap();
    assert!(!db.exists(notes).unwrap());
    println!("duplicate_revision failed. Both earlier inserts rolled back.");
}

// Only the outer commit makes the note and its revision visible to a reader.
fn callbacks(db: &Postgres<'_>) {
    let observed = std::cell::Cell::new(false);
    let report = db.transaction_with_callbacks(|tx| {
        let body = Text::parse(b"Callback note", 256).unwrap();
        let insert = Note::insert()?.set(Note::body()?, &body)?;
        let note = tx.insert(insert)?.unwrap();
        let id = note.id;
        let discarded = tx.savepoint(|child| {
            let extra = Note::insert()
                .unwrap()
                .set(Note::body().unwrap(), &body)
                .unwrap();
            let extra_id = child.insert(extra).unwrap().unwrap().id;
            child.after_commit(|| panic!("discarded note committed"));
            child.after_rollback(move || {
                assert!(!db.exists(by_id(extra_id)).unwrap());
                Ok(())
            });
            Err::<(), _>(extra_id)
        });
        let Err(SavepointError::Operation(extra_id)) = discarded else {
            panic!("expected local rollback")
        };
        assert!(!tx.exists(by_id(extra_id)).unwrap());
        tx.savepoint(|child| {
            child.insert(revision(&note)?)?.unwrap();
            child.after_commit(move || {
                assert!(db.exists(by_id(id)).unwrap());
                Err("index unavailable")
            });
            child.after_rollback(|| panic!("revision rolled back"));
            Ok::<_, WriteError<Error>>(())
        })
        .unwrap();
        assert!(!db.exists(by_id(id)).unwrap());
        tx.after_commit(|| {
            observed.set(true);
            Ok(())
        });
        Ok::<_, WriteError<Error>>(id)
    });
    let id = report.result.unwrap();
    assert_eq!(
        report.callback_errors,
        [CallbackError::AfterCommit("index unavailable")]
    );
    assert!(observed.get());
    assert!(db.exists(by_id(id)).unwrap());
    println!("The note and revision committed. A failed indexing callback did not replay the write or skip the next callback.");
}

fn main() {
    let db = Postgres::new(5432, "pack", "pack_app").unwrap();
    let body = Text::parse(b"Ada's $1", 256).unwrap();
    let id = db.sandbox(|tx| {
        let mut rows = tx.fetch(Query::<Note>::one(
            "INSERT INTO public.notes (body) VALUES ($1) RETURNING id, body, version, created_at, public_id",
            &[Param::Text(body.as_bytes())],
        ))?;
        let note = rows.pop().unwrap();
        let id = note.id;
        let mut same = by_id(id);
        same.eq(&Note::public_id()?, &note.public_id)?;
        same.eq(&Note::created_at()?, &note.created_at)?;
        let column = Note::created_at()?;
        let bounds = tx.aggregate_all(same, (column.min(), column.max()))?;
        assert_eq!(bounds, (Some(note.created_at), Some(note.created_at)));
        assert_eq!(tx.all(by_id(id))?[0].id, id);
        assert!(db.all(by_id(id))?.is_empty());
        Ok::<_, FetchError<Error>>(id)
    }).unwrap();
    assert!(db.all(by_id(id)).unwrap().is_empty());
    let failed =
        db.transaction(|tx| tx.query("INSERT INTO public.notes (body) VALUES ($1)", &[b""], 0));
    assert!(matches!(
        failed,
        Err(TransactionError::Operation(Error::Constraint(error))) if error.kind == Constraint::Check && error.matches("public", "notes", "notes_body_check")
    ));
    println!("A typed read saw its own write. A second session saw no uncommitted data. Rollback and CHECK rejection confirmed.");
    let log = QueryLog::new(16).unwrap();
    named_rollback(&db.with_query_log(&log));
    let batch = log.drain();
    assert_eq!(batch.dropped, 0);
    let failed = batch
        .events
        .iter()
        .find(|event| event.outcome != QueryOutcome::Success)
        .unwrap();
    assert_eq!(failed.kind, QueryKind::Insert);
    assert_eq!(failed.outcome, QueryOutcome::Constraint(Constraint::Unique));
    assert!(failed.transaction.is_some());
    let steps: Vec<_> = batch
        .events
        .iter()
        .filter(|event| event.transaction == failed.transaction)
        .map(|event| event.kind)
        .collect();
    assert_eq!(
        steps,
        [
            QueryKind::Begin,
            QueryKind::Insert,
            QueryKind::Insert,
            QueryKind::Insert,
            QueryKind::Rollback
        ]
    );
    println!(
        "Failed transaction: {:?}. No SQL or note data recorded.",
        steps
    );
    callbacks(&db);
}
