use super::*;

struct Project(Id);

impl Model for Project {
    fn from_row(fields: &[Option<Vec<u8>>]) -> Result<Self, RowError> {
        Ok(Self(Row::new(fields, 1)?.id(0)?))
    }
}

struct Ticket {
    id: Id,
    project: Id,
}

impl Model for Ticket {
    fn from_row(fields: &[Option<Vec<u8>>]) -> Result<Self, RowError> {
        let row = Row::new(fields, 2)?;
        Ok(Self {
            id: row.id(0)?,
            project: row.id(1)?,
        })
    }
}

fn id(value: i64) -> Id {
    Id::new(value).unwrap()
}

fn ticket(id_value: i64, project: i64) -> Ticket {
    Ticket {
        id: id(id_value),
        project: id(project),
    }
}

fn project_query(limit: u16) -> Select<Project> {
    Select::new(
        Table::new("public", "projects", &["id"]).unwrap(),
        PageLimit::new(limit).unwrap(),
    )
}

fn ticket_query(limit: u16) -> Select<Ticket> {
    Select::new(
        Table::new("public", "tickets", &["id", "project_id"]).unwrap(),
        PageLimit::new(limit).unwrap(),
    )
}

fn ticket_row(id_value: &[u8], project: &[u8]) -> RawRow {
    vec![Some(id_value.to_vec()), Some(project.to_vec())]
}

fn project_row(id_value: &[u8]) -> RawRow {
    vec![Some(id_value.to_vec())]
}

fn has_many() -> HasMany<Project, Ticket> {
    HasMany::new(
        |parent| parent.0,
        |child| child.project,
        Column::new("project_id").unwrap(),
    )
}

fn belongs_to() -> BelongsTo<Ticket, Project> {
    BelongsTo::new(
        |child| child.project,
        |parent| parent.0,
        Column::new("id").unwrap(),
    )
}

#[test]
fn composed_select_keeps_values_out_of_sql_in_both_dialects() {
    let table = Table::<Ticket>::new("public", "tickets", &["id", "title", "active"]).unwrap();
    let title = Text::parse(b"Ada's title; $2?3", 64).unwrap();
    let mut query = Select::new(table, PageLimit::new(6).unwrap());
    query
        .eq(&Column::new("title").unwrap(), &title)
        .unwrap()
        .eq(&Column::new("active").unwrap(), &true)
        .unwrap()
        .gt(&Column::new("id").unwrap(), &15i64)
        .unwrap()
        .order_by(&Column::<Ticket, Text>::new("title").unwrap(), Order::Desc)
        .unwrap()
        .order_by(&Column::<Ticket, Id>::new("id").unwrap(), Order::Asc)
        .unwrap();
    assert_eq!(query.dialect(), Dialect::Postgres);
    assert_eq!(
        query.sql(),
        r#"SELECT "id", "title", "active" FROM "public"."tickets" WHERE "title" = $1 AND "active" = $2 AND "id" > $3 ORDER BY "title" DESC, "id" ASC LIMIT $4"#
    );
    query.with_dialect(Dialect::Sqlite);
    assert_eq!(
        query.sql(),
        r#"SELECT "id", "title", "active" FROM "public"."tickets" WHERE "title" = ?1 AND "active" = ?2 AND "id" > ?3 ORDER BY "title" DESC, "id" ASC LIMIT ?4"#
    );
    assert_eq!(
        query.bind_values(),
        vec![
            b"Ada's title; $2?3".to_vec(),
            b"true".to_vec(),
            b"15".to_vec(),
            b"6".to_vec()
        ]
    );
}

#[test]
fn invalid_terms_and_binding_overflow_leave_select_intact() {
    assert!(matches!(
        Column::<Ticket, Id>::new("x\""),
        Err(BuildError::InvalidIdentifier)
    ));
    assert!(matches!(
        Column::<Ticket, Id>::new("2x"),
        Err(BuildError::InvalidIdentifier)
    ));
    assert!(matches!(
        Column::<Ticket, Id>::new("x-y"),
        Err(BuildError::InvalidIdentifier)
    ));
    assert!(matches!(
        Column::<Ticket, Id>::new("X"),
        Err(BuildError::InvalidIdentifier)
    ));
    assert!(matches!(
        Table::<Ticket>::new("public", "tickets", &["id", "id"]),
        Err(BuildError::DuplicateColumn)
    ));
    assert!(matches!(
        Table::<Ticket>::new("public", "tickets", &[]),
        Err(BuildError::ColumnCount)
    ));

    let mut query = ticket_query(2);
    let unknown = Column::<Ticket, Id>::new("other").unwrap();
    let key = Column::<Ticket, Id>::new("id").unwrap();
    assert!(matches!(
        query.eq(&unknown, &id(1)),
        Err(BuildError::UnknownColumn)
    ));
    assert!(matches!(
        query.where_in(&key, &[]),
        Err(BuildError::EmptyFilter)
    ));
    query.where_in(&key, &[id(1); 15]).unwrap();
    assert!(matches!(
        query.eq(&key, &id(2)),
        Err(BuildError::TooManyBindings)
    ));
    assert!(query.sql().ends_with("$14, $15) LIMIT $16"));
    assert_eq!(query.bind_values().len(), 16);
    assert_eq!(query.bind_values()[15], b"2");
}

#[test]
fn typed_scalars_keep_null_and_malformed_tokens_distinct() {
    let fields = [
        Some(b"-9223372036854775808".to_vec()),
        Some(b"9223372036854775807".to_vec()),
        Some(b"-9223372036854775809".to_vec()),
        Some(b"-0".to_vec()),
        Some(b"0".to_vec()),
        Some(b"t".to_vec()),
        Some(b"false".to_vec()),
        Some(b"1".to_vec()),
        Some(b"0".to_vec()),
        Some(b"TRUE".to_vec()),
        None,
    ];
    let row = Row::new(&fields, 11).unwrap();
    assert_eq!(row.i64(0), Ok(i64::MIN));
    assert_eq!(row.i64(1), Ok(i64::MAX));
    assert!(matches!(row.i64(2), Err(RowError::Invalid { .. })));
    assert!(matches!(row.i64(3), Err(RowError::Invalid { .. })));
    assert_eq!(row.i64(4), Ok(0));
    assert_eq!(row.boolean(5), Ok(true));
    assert_eq!(row.boolean(6), Ok(false));
    assert_eq!(row.boolean(7), Ok(true));
    assert_eq!(row.boolean(8), Ok(false));
    assert!(matches!(row.boolean(9), Err(RowError::Invalid { .. })));
    assert_eq!(row.boolean(10), Err(RowError::Null { column: 10 }));
    assert_eq!(Param::Integer(i64::MIN).to_bytes(), b"-9223372036854775808");
    assert_eq!(Param::Boolean(false).to_bytes(), b"false");
}

#[test]
fn has_many_batches_and_preserves_parent_and_child_order() {
    let parents = [Project(id(2)), Project(id(1)), Project(id(3))];
    let mut query = ticket_query(6);
    query.gt(&Column::new("id").unwrap(), &id(5)).unwrap();
    query
        .order_by(&Column::<Ticket, Id>::new("id").unwrap(), Order::Asc)
        .unwrap();
    let loaded = has_many().preload_many(&parents, query, |sql, params, cap| {
        assert_eq!(sql, r#"SELECT "id", "project_id" FROM "public"."tickets" WHERE "id" > $1 AND "project_id" IN ($2, $3, $4) ORDER BY "id" ASC LIMIT $5"#);
        assert!(params.len() == 5 && params[0] == b"5" && params[1] == b"2" && params[2] == b"1" && params[3] == b"3" && params[4] == b"6");
        assert_eq!(cap, 6);
        Ok::<RawRows, ()>(vec![ticket_row(b"7", b"1"), ticket_row(b"8", b"2"), ticket_row(b"9", b"1")])
    }).unwrap();
    assert_eq!(loaded[0].parent, id(2));
    assert_eq!(loaded[0].rows[0].id, id(8));
    assert_eq!(loaded[1].parent, id(1));
    assert_eq!(loaded[1].rows[0].id, id(7));
    assert_eq!(loaded[1].rows[1].id, id(9));
    assert_eq!(loaded[2].parent, id(3));
    assert!(loaded[2].rows.is_empty());
}

#[test]
fn has_many_rejects_duplicate_requests_and_unrelated_rows() {
    let pair = [Project(id(1)), Project(id(1))];
    assert!(matches!(
        has_many().preload_many(&pair, ticket_query(10), |_, _, _| -> Result<RawRows, ()> {
            panic!("adapter should be skipped")
        }),
        Err(PreloadError::DuplicateRequestedParent { index: 1 })
    ));
    assert!(matches!(
        has_many().preload(
            &Project(id(1)),
            ticket_query(10),
            |_, _, _| Ok::<RawRows, ()>(vec![ticket_row(b"7", b"2")])
        ),
        Err(PreloadError::UnexpectedChild { row: 0 })
    ));
    assert!(has_many()
        .preload_many(&[], ticket_query(10), |_, _, _| -> Result<RawRows, ()> {
            panic!("adapter should be skipped")
        })
        .unwrap()
        .is_empty());
}

#[test]
fn belongs_to_batches_distinct_keys_and_links_repeated_keys() {
    let children = [ticket(10, 1), ticket(11, 2), ticket(12, 1)];
    let mut query = project_query(2);
    query.with_dialect(Dialect::Sqlite);
    let result = belongs_to()
        .preload_many(&children, query, |sql, params, cap| {
            assert_eq!(
                sql,
                r#"SELECT "id" FROM "public"."projects" WHERE "id" IN (?1, ?2) LIMIT ?3"#
            );
            assert!(
                params.len() == 3 && params[0] == b"1" && params[1] == b"2" && params[2] == b"2"
            );
            assert_eq!(cap, 2);
            Ok::<RawRows, ()>(vec![project_row(b"2"), project_row(b"1")])
        })
        .unwrap();
    assert_eq!(result.parents[0].0, id(2));
    assert_eq!(result.parents[1].0, id(1));
    assert_eq!(result.child_to_parent, vec![1, 0, 1]);
}

#[test]
fn belongs_to_checks_presence_uniqueness_and_adequate_cap() {
    let children = [ticket(10, 1), ticket(11, 2)];
    let result = belongs_to().preload_many(
        &children,
        project_query(1),
        |_, _, _| -> Result<RawRows, ()> { panic!("adapter should be skipped") },
    );
    assert!(matches!(
        result,
        Err(PreloadError::ParentLimitTooSmall {
            required: 2,
            limit: 1
        })
    ));
    let result = belongs_to().preload_many(&children, project_query(2), |_, _, _| {
        Ok::<RawRows, ()>(vec![project_row(b"1")])
    });
    assert!(matches!(
        result,
        Err(PreloadError::MissingParent { child: 1 })
    ));
    let result = belongs_to().preload_many(&children, project_query(2), |_, _, _| {
        Ok::<RawRows, ()>(vec![project_row(b"1"), project_row(b"1")])
    });
    assert!(matches!(
        result,
        Err(PreloadError::DuplicateReturnedParent { row: 1 })
    ));
    let result = belongs_to().preload_many(&children, project_query(2), |_, _, _| {
        Ok::<RawRows, ()>(vec![project_row(b"3")])
    });
    assert!(matches!(
        result,
        Err(PreloadError::UnexpectedParent { row: 0 })
    ));
}

#[test]
fn null_predicates_preserve_association_and_limit_slots() {
    let mut query = ticket_query(6);
    let key = Column::<Ticket, Id>::new("id").unwrap();
    let project = Column::<Ticket, Id>::new("project_id").unwrap();
    query
        .gt(&key, &id(3))
        .unwrap()
        .is_not_null(&project)
        .unwrap();
    has_many()
        .preload_many(&[Project(id(5)), Project(id(8))], query, |sql, params, cap| {
            assert!(sql.ends_with(
                r#"WHERE "id" > $1 AND "project_id" IS NOT NULL AND "project_id" IN ($2, $3) LIMIT $4"#
            ));
            assert_eq!(params, [b"3", b"5", b"8", b"6"]);
            assert_eq!(cap, 6);
            Ok::<RawRows, ()>(vec![])
        })
        .unwrap();

    let mut query = ticket_query(3);
    query.with_dialect(Dialect::Sqlite);
    query.is_null(&project).unwrap().eq(&key, &id(4)).unwrap();
    assert!(query
        .sql()
        .ends_with(r#"WHERE "project_id" IS NULL AND "id" = ?1 LIMIT ?2"#));
    assert_eq!(query.bind_values(), [b"4".to_vec(), b"3".to_vec()]);
}

#[test]
fn zero_binding_terms_still_have_column_and_count_limits() {
    let mut query = ticket_query(2);
    let key = Column::<Ticket, Id>::new("id").unwrap();
    let missing = Column::<Ticket, Id>::new("other").unwrap();
    assert!(matches!(
        query.is_null(&missing),
        Err(BuildError::UnknownColumn)
    ));
    query.where_in(&key, &[id(1); 15]).unwrap();
    for _ in 0..63 {
        query.is_not_null(&key).unwrap();
    }
    let prior = query.sql();
    assert!(prior.ends_with("IS NOT NULL LIMIT $16"));
    assert!(matches!(
        query.is_null(&key),
        Err(BuildError::TooManyFilters)
    ));
    assert_eq!(prior, query.sql());
    assert_eq!(query.bind_values().len(), 16);
}
