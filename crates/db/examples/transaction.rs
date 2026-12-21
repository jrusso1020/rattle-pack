//! Run against the disposable Notes schema via scripts/showcase notes.
use pack_db::postgres::{Constraint, Error, Postgres};
use pack_db::{Column, Id, Model, PageLimit, Param, Query, Row, RowError, Select, Table, Text};
use pack_db::{Database, Session, TransactionError};

struct Note(Id);
impl Model for Note {
    fn from_row(fields: &[Option<Vec<u8>>]) -> Result<Self, RowError> {
        Ok(Self(Row::new(fields, 1)?.id(0)?))
    }
}

fn by_id(id: Id) -> Select<Note> {
    let table = Table::new("public", "notes", &["id"]).unwrap();
    let mut query = Select::new(table, PageLimit::new(1).unwrap());
    query.eq(&Column::new("id").unwrap(), &id).unwrap();
    query
}

fn main() {
    let db = Postgres::new(5432, "pack", "pack_app").unwrap();
    let body = Text::parse(b"Ada's $1", 256).unwrap();
    let result = db.transaction(|tx| {
        let mut rows = tx
            .fetch(Query::<Note>::one(
                "INSERT INTO public.notes (body) VALUES ($1) RETURNING id",
                &[Param::Text(body.as_bytes())],
            ))
            .unwrap();
        let id = rows.pop().unwrap().0;
        assert_eq!(tx.all(by_id(id)).unwrap()[0].0, id);
        assert!(db.all(by_id(id)).unwrap().is_empty());
        Err::<(), Id>(id)
    });
    let Err(TransactionError::Operation(id)) = result else {
        panic!("expected rollback")
    };
    assert!(db.all(by_id(id)).unwrap().is_empty());
    let failed =
        db.transaction(|tx| tx.query("INSERT INTO public.notes (body) VALUES ($1)", &[b""], 0));
    assert!(matches!(
        failed,
        Err(TransactionError::Operation(Error::Constraint(error))) if error.kind == Constraint::Check && error.matches("public", "notes", "notes_body_check")
    ));
    println!("A typed read saw its own write. A second session saw no uncommitted data. Rollback and CHECK rejection confirmed.");
}
