use pack_model::{FetchError, Id, Model, PageLimit, Param, Query, RawRows, Row, RowError, Text};

struct Ticket {
    id: Id,
    project: Id,
    title: Text,
}

impl Model for Ticket {
    fn from_row(fields: &[Option<Vec<u8>>]) -> Result<Self, RowError> {
        let row = Row::new(fields, 3)?;
        Ok(Self {
            id: row.id(0)?,
            project: row.id(1)?,
            title: row.text(2, 80)?,
        })
    }
}

fn main() {
    let project = Id::parse(b"42").unwrap();
    let limit = PageLimit::new(10).unwrap();
    let params = [Param::Id(project), Param::Limit(limit)];
    let query = Query::<Ticket>::many(
        "SELECT id, project_id, title FROM tickets WHERE project_id = $1 ORDER BY id LIMIT $2",
        &params,
        limit,
    );
    let tickets = query
        .fetch(|sql, params, max_rows| {
            assert_eq!(sql, query.sql());
            assert!(params.len() == 2 && params[0] == b"42" && params[1] == b"10");
            assert_eq!(max_rows, 10);
            // A repository would return these raw fields in statement order.
            Ok::<RawRows, ()>(vec![vec![
                Some(b"7".to_vec()),
                Some(b"42".to_vec()),
                Some(b"Review Ada's update".to_vec()),
            ]])
        })
        .unwrap();
    assert_eq!(tickets.len(), 1);
    let ticket = &tickets[0];
    assert_eq!(ticket.project, project);
    assert_eq!(ticket.title.as_bytes(), b"Review Ada's update");
    assert!(matches!(
        query.fetch(|_, _, _| Ok::<RawRows, ()>(vec![vec![Some(b"7".to_vec()), None, None]])),
        Err(FetchError::Decode {
            row: 0,
            error: RowError::Null { column: 1 }
        })
    ));
    println!(
        "Decoded ticket {} for project {}",
        ticket.id.get(),
        project.get()
    );
}
