//! Select a filtered board and preload its inverse project links.
use pack_model::{
    BelongsTo, Column, HasMany, Id, Model, Order, PageLimit, RawRows, Row, RowError, Select, Table,
    Text,
};

struct Project {
    id: Id,
    name: Text,
}

impl Model for Project {
    fn from_row(fields: &[Option<Vec<u8>>]) -> Result<Self, RowError> {
        let row = Row::new(fields, 2)?;
        Ok(Self {
            id: row.id(0)?,
            name: row.text(1, 60)?,
        })
    }
}

struct Ticket {
    id: Id,
    project: Id,
    status: Text,
}

impl Model for Ticket {
    fn from_row(fields: &[Option<Vec<u8>>]) -> Result<Self, RowError> {
        let row = Row::new(fields, 3)?;
        Ok(Self {
            id: row.id(0)?,
            project: row.id(1)?,
            status: row.text(2, 12)?,
        })
    }
}

fn main() {
    let project = Project {
        id: Id::new(42).unwrap(),
        name: Text::parse(b"Dispatch", 60).unwrap(),
    };
    let page = PageLimit::new(10).unwrap();
    let tickets =
        Table::<Ticket>::new("public", "tickets", &["id", "project_id", "status"]).unwrap();
    let mut board = Select::new(tickets, page);
    let open = Text::parse(b"open", 12).unwrap();
    board.eq(&Column::new("status").unwrap(), &open).unwrap();
    board
        .gt(&Column::new("id").unwrap(), &Id::new(5).unwrap())
        .unwrap();
    board
        .order_by(&Column::<Ticket, Id>::new("id").unwrap(), Order::Asc)
        .unwrap();

    let children = HasMany::new(
        |parent: &Project| parent.id,
        |child: &Ticket| child.project,
        Column::new("id").unwrap(),
        Column::new("project_id").unwrap(),
    );
    let tickets = children
        .preload(&project, board, |sql, bindings, cap| {
            assert!(sql.contains(r#""project_id" IN ($3)"#));
            assert!(
                bindings.len() == 4
                    && bindings[0] == b"open"
                    && bindings[1] == b"5"
                    && bindings[2] == b"42"
                    && bindings[3] == b"10"
            );
            assert_eq!(cap, 10);
            Ok::<RawRows, ()>(vec![
                vec![
                    Some(b"7".to_vec()),
                    Some(b"42".to_vec()),
                    Some(b"open".to_vec()),
                ],
                vec![
                    Some(b"8".to_vec()),
                    Some(b"42".to_vec()),
                    Some(b"open".to_vec()),
                ],
            ])
        })
        .unwrap();
    assert_eq!(tickets[0].id.get(), 7);
    assert_eq!(tickets[1].status, open);

    let projects = Table::<Project>::new("public", "projects", &["id", "name"]).unwrap();
    let parent = BelongsTo::new(
        |child: &Ticket| child.project,
        |parent: &Project| parent.id,
        Column::new("project_id").unwrap(),
        Column::new("id").unwrap(),
    );
    let loaded = parent
        .preload_many(&tickets, Select::new(projects, page), |sql, bindings, _| {
            assert!(sql.contains(r#""id" IN ($1)"#));
            assert!(bindings.len() == 2 && bindings[0] == b"42" && bindings[1] == b"10");
            Ok::<RawRows, ()>(vec![vec![Some(b"42".to_vec()), Some(b"Dispatch".to_vec())]])
        })
        .unwrap();
    assert_eq!(loaded.parents.len(), 1);
    assert_eq!(loaded.parents[0].name, project.name);
    assert_eq!(loaded.child_to_parent, vec![0, 0]);
    println!(
        "Loaded {} open tickets and {} shared project.",
        tickets.len(),
        loaded.parents.len()
    );
}
