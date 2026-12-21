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

#[test]
fn patterns_bind_escaped_literals_and_explicit_wildcards_in_order() -> Result<(), BuildError> {
    let table = Table::<Ticket>::new("public", "tickets", &["id", "title"])?;
    let mut query = Select::new(table, PageLimit::new(4).unwrap());
    let title = Column::new("title")?;
    let term = Text::parse(br"Ada's $1!%_\", 32).unwrap();
    query
        .is_not_null(&title)?
        .where_in(&Column::new("id")?, &[id(2), id(3)])?
        .like(&title, LikePattern::Literal(&term))?
        .ilike(&title, LikePattern::Contains(&term))?
        .like(&title, LikePattern::StartsWith(&term))?
        .like(&title, LikePattern::EndsWith(&term))?
        .like(&title, LikePattern::Wildcards(&term))?;
    assert_eq!(
        query.sql(),
        r#"SELECT "id", "title" FROM "public"."tickets" WHERE "title" IS NOT NULL AND "id" IN ($1, $2) AND "title" LIKE $3 ESCAPE '!' AND "title" ILIKE $4 ESCAPE '!' AND "title" LIKE $5 ESCAPE '!' AND "title" LIKE $6 ESCAPE '!' AND "title" LIKE $7 ESCAPE '!' LIMIT $8"#
    );
    assert_eq!(
        query.bind_values(),
        [
            b"2".to_vec(),
            b"3".to_vec(),
            br"Ada's $1!!!%!_\".to_vec(),
            br"%Ada's $1!!!%!_\%".to_vec(),
            br"Ada's $1!!!%!_\%".to_vec(),
            br"%Ada's $1!!!%!_\".to_vec(),
            br"Ada's $1!!%_\".to_vec(),
            b"4".to_vec(),
        ]
    );
    Ok(())
}

#[test]
fn rejected_patterns_preserve_query_and_binding_limits() -> Result<(), BuildError> {
    let table = Table::<Ticket>::new("public", "tickets", &["id", "title"])?;
    let mut query = Select::new(table, PageLimit::new(1).unwrap());
    let title = Column::new("title")?;
    let term = Text::parse(&[b'%'; 4095], 4095).unwrap();
    query.like(&title, LikePattern::Contains(&term))?;
    assert_eq!(query.bind_values()[0].len(), 8192);
    let before = (query.sql(), query.bind_values());
    let big = Text::parse(&[b'!'; 4096], 4096).unwrap();
    assert_eq!(
        query.ilike(&title, LikePattern::StartsWith(&big)).err(),
        Some(BuildError::InvalidBinding)
    );
    assert_eq!(
        query
            .like(&Column::new("missing")?, LikePattern::Literal(&term))
            .err(),
        Some(BuildError::UnknownColumn)
    );
    assert_eq!((query.sql(), query.bind_values()), before);
    query.where_in(&Column::new("id")?, &[id(1); 14])?;
    let before = (query.sql(), query.bind_values());
    assert_eq!(
        query.like(&title, LikePattern::Literal(&term)).err(),
        Some(BuildError::TooManyBindings)
    );
    assert_eq!((query.sql(), query.bind_values()), before);
    Ok(())
}

#[test]
fn grouped_scopes_keep_cursor_and_parent_constraints_outside_or() -> Result<(), BuildError> {
    let key = Column::<Ticket, Id>::new("id")?;
    let parent = Column::<Ticket, Id>::new("project_id")?;
    let scope = key
        .is_in(&[id(4), id(7)])?
        .or(parent.is_null().and(key.gt(&id(9)))?)?
        .and(parent.eq(&id(8)).negate())?;
    let mut query = ticket_query(6);
    query.gt(&key, &id(3))?.filter(scope.clone())?;
    has_many().preload_many(&[Project(id(5))], query, |sql, params, _| {
        assert!(sql.ends_with(r#"WHERE "id" > $1 AND (("id" IN ($2, $3) OR ("project_id" IS NULL AND "id" > $4)) AND NOT ("project_id" = $5)) AND "project_id" IN ($6) LIMIT $7"#));
        assert_eq!(params, [b"3", b"4", b"7", b"9", b"8", b"5", b"6"]);
        Ok::<RawRows, ()>(vec![])
    }).unwrap();
    let mut other = ticket_query(2);
    other
        .filter(scope.negate().negate())?
        .with_dialect(Dialect::Sqlite);
    assert!(other.sql().ends_with(r#"WHERE (("id" IN (?1, ?2) OR ("project_id" IS NULL AND "id" > ?3)) AND NOT ("project_id" = ?4)) LIMIT ?5"#));
    assert_eq!(other.bind_values(), [b"4", b"7", b"9", b"8", b"2"]);
    Ok(())
}

#[test]
fn predicates_reject_invalid_groups_without_changing_the_query() -> Result<(), BuildError> {
    let key = Column::<Ticket, Id>::new("id")?;
    let missing = Column::<Ticket, Id>::new("missing")?;
    let mut query = ticket_query(3);
    query.where_in(&key, &[id(1); 14])?;
    let before = (query.sql(), query.bind_values());
    let unknown = key.is_null().or(missing.eq(&id(2)))?.negate();
    assert_eq!(query.filter(unknown).err(), Some(BuildError::UnknownColumn));
    let pair = key.eq(&id(1)).or(key.eq(&id(2)))?;
    assert_eq!(query.filter(pair).err(), Some(BuildError::TooManyBindings));
    assert_eq!(key.is_in(&[]).err(), Some(BuildError::EmptyFilter));
    assert_eq!(
        key.is_in(&[id(2); 16]).err(),
        Some(BuildError::TooManyBindings)
    );
    assert_eq!(
        key.is_in(&[id(2); 15])?.and(key.eq(&id(1))).err(),
        Some(BuildError::TooManyBindings)
    );
    let mut group = key.is_null();
    for _ in 1..64 {
        group = group.or(key.is_not_null())?.negate();
    }
    assert_eq!(
        group.clone().and(key.is_null()).err(),
        Some(BuildError::TooManyFilters)
    );
    assert_eq!(
        query.filter(group.clone()).err(),
        Some(BuildError::TooManyFilters)
    );
    assert_eq!((query.sql(), query.bind_values()), before);
    let mut full = ticket_query(1);
    full.filter(group)?;
    assert_eq!(full.sql().matches(" IS ").count(), 64);
    assert_eq!(full.bind_values(), [b"1"]);
    Ok(())
}

#[test]
fn summaries_preserve_scope_and_send_only_relevant_bindings() -> Result<(), BuildError> {
    let mut query = ticket_query(3);
    let key = Column::new("id")?;
    let project = Column::new("project_id")?;
    query
        .gt(&key, &id(1))?
        .filter(project.eq(&id(8)).or(project.is_null())?)?
        .order_by(&key, Order::Desc)?;
    let source = r#" FROM "public"."tickets" WHERE "id" > $1 AND ("project_id" = $2 OR "project_id" IS NULL)"#;
    let page = query
        .fetch_count(true, |sql, params, cap| {
            assert_eq!(
                sql,
                format!("SELECT COUNT(*) FROM (SELECT 1{source} LIMIT $3) AS page")
            );
            assert_eq!(params, [b"1", b"8", b"3"]);
            assert_eq!(cap, 1);
            Ok::<_, ()>(vec![project_row(b"3")])
        })
        .unwrap();
    assert_eq!(page, 3);
    let total = query
        .fetch_count(false, |sql, params, cap| {
            assert_eq!(sql, format!("SELECT COUNT(*){source}"));
            assert_eq!(params, [b"1", b"8"]);
            assert_eq!(cap, 1);
            Ok::<_, ()>(vec![project_row(b"100")])
        })
        .unwrap();
    assert_eq!(total, 100);
    let any = query
        .fetch_exists(|sql, params, cap| {
            assert_eq!(sql, format!("SELECT EXISTS (SELECT 1{source})"));
            assert_eq!(params, [b"1", b"8"]);
            assert_eq!(cap, 1);
            Ok::<_, ()>(vec![project_row(b"t")])
        })
        .unwrap();
    assert!(any);
    Ok(())
}

#[test]
fn summaries_require_exactly_one_well_formed_scalar() {
    let q = project_query(2);
    let count = |rows| q.fetch_count(true, |_, _, _| Ok::<_, ()>(rows));
    assert_eq!(count(vec![]), Err(FetchError::MissingScalar));
    assert_eq!(count(vec![project_row(b"0")]), Ok(0));
    assert_eq!(
        count(vec![project_row(b"0"); 2]),
        Err(FetchError::TooManyRows {
            limit: 1,
            actual: 2
        })
    );
    for row in [
        project_row(b"-1"),
        project_row(b"3"),
        project_row(b"bogus"),
        vec![None],
        vec![],
        ticket_row(b"1", b"2"),
    ] {
        assert!(matches!(
            count(vec![row]),
            Err(FetchError::Decode { row: 0, .. })
        ));
    }
    assert_eq!(
        q.fetch_exists(|_, _, _| Ok::<_, ()>(vec![project_row(b"f")])),
        Ok(false)
    );
    assert!(matches!(
        q.fetch_exists(|_, _, _| Ok::<_, ()>(vec![project_row(b"yes")])),
        Err(FetchError::Decode { .. })
    ));
    assert_eq!(
        q.fetch_exists(|_, _, _| Err("offline")),
        Err(FetchError::Adapter("offline"))
    );
}

#[test]
fn summary_limits_use_the_final_slot_only_when_needed() -> Result<(), BuildError> {
    let key = Column::<Project, Id>::new("id")?;
    let mut query = project_query(64);
    let ids: Vec<_> = (1..=15).map(id).collect();
    query.filter(key.is_in(&ids)?)?;
    let values: Vec<_> = (1..=15).map(|i| i.to_string().into_bytes()).collect();
    let page = query
        .fetch_count(true, |sql, params, cap| {
            assert!(sql.ends_with("$14, $15) LIMIT $16) AS page"));
            assert_eq!(&params[..15], values);
            assert_eq!(params[15], b"64");
            assert_eq!(cap, 1);
            Ok::<_, ()>(vec![project_row(b"15")])
        })
        .unwrap();
    assert_eq!(page, 15);
    let total = query
        .fetch_count(false, |sql, params, _| {
            assert!(sql.ends_with("$14, $15)"));
            assert_eq!(params, values);
            Ok::<_, ()>(vec![project_row(b"15")])
        })
        .unwrap();
    assert_eq!(total, 15);
    assert!(query
        .fetch_exists(|sql, params, _| {
            assert!(sql.ends_with("$14, $15))"));
            assert_eq!(params, values);
            Ok::<_, ()>(vec![project_row(b"t")])
        })
        .unwrap());
    Ok(())
}
