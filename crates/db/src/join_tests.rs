use super::*;

model! {
    #[derive(Debug, PartialEq, Eq)]
    struct Author("library", "authors") {
        key: Id => "author_id",
        name: Text(8),
        mentor: Option<Id> => "mentor_id",
    }
}
model! {
    #[derive(Debug, PartialEq, Eq)]
    struct Book("books") {
        id: Id,
        writer: Option<Id> => "author_id",
        name: Text(8),
    }
}
associations! {
    has_many Author::books(key) => Book::author(writer?);
    has_many Author::students(key) => Author::teacher(mentor?);
}

fn two() -> PageLimit {
    PageLimit::new(2).unwrap()
}
fn v(s: &str) -> Option<Vec<u8>> {
    Some(s.as_bytes().to_vec())
}
fn ada() -> RawRow {
    vec![v("1"), v("Ada"), None]
}
fn book() -> RawRow {
    vec![v("9"), v("1"), v("moon")]
}

#[test]
fn inner_join_qualifies_predicates_and_binds_on_before_where() -> Result<(), BuildError> {
    let mut books = Book::select(two())?.page_by(Book::id()?, Order::Asc, Id::new(4))?;
    books.filter(
        Book::writer()?
            .is_not_null()
            .and(Book::name()?.eq(&Text::parse(b"$1'", 8).unwrap()))?,
    )?;
    let mut q = books.inner_join(Book::author()?)?;
    q.on(Author::name()?
        .eq(&Text::parse(b"Ada", 8).unwrap())
        .or(Author::mentor()?.is_null())?)?
        .order_by(&Author::key()?, Order::Desc)?;
    let expected = concat!(
        r#"SELECT l."id", l."author_id", l."name", r."author_id", r."name", r."mentor_id" "#,
        r#"FROM "public"."books" AS l INNER JOIN "library"."authors" AS r "#,
        r#"ON l."author_id" = r."author_id" AND (r."name" = $1 OR r."mentor_id" IS NULL) "#,
        r#"WHERE l."id" > $2 AND (l."author_id" IS NOT NULL AND l."name" = $3) "#,
        r#"ORDER BY l."id" ASC, r."author_id" DESC LIMIT $4"#,
    );
    let rows = q
        .run(Dialect::Postgres, |sql, params, cap| {
            assert_eq!(sql, expected);
            assert_eq!(params, [b"Ada".as_slice(), b"4", b"$1'", b"2"]);
            assert_eq!(cap, 2);
            Ok::<_, ()>(vec![[book(), ada()].concat()])
        })
        .unwrap();
    let (item, author): &(Book, Author) = &rows[0];
    assert_eq!(item.writer, Some(author.key));
    Ok(())
}

#[test]
fn left_join_preserves_unmatched_and_repeated_rows() -> Result<(), BuildError> {
    let mut scope = Author::select(two())?;
    scope.eq(&Author::key()?, &Id::new(1).unwrap())?;
    let mut query = scope.left_join(Author::books()?)?;
    query.on(Book::id()?.lt(&Id::new(3).unwrap()))?;
    let suffix = concat!(
        r#"AS r ON l."author_id" = r."author_id" AND r."id" < ?1 "#,
        r#"WHERE l."author_id" = ?2 LIMIT ?3"#,
    );
    let rows = query
        .run(Dialect::Sqlite, |sql, params, _| {
            assert!(sql.ends_with(suffix));
            assert_eq!(params, [b"3", b"1", b"2"]);
            Ok::<_, ()>(vec![[ada(), vec![None; 3]].concat()])
        })
        .unwrap();
    assert!(rows[0].1.is_none());
    let rows = Author::select(two())?
        .left_join(Author::books()?)?
        .run(Dialect::Postgres, |_, _, _| {
            Ok::<_, ()>(vec![
                [ada(), book()].concat(),
                [ada(), vec![v("10"), v("1"), v("star")]].concat(),
            ])
        })
        .unwrap();
    assert_eq!(rows[0].0, rows[1].0);
    assert_ne!(rows[0].1, rows[1].1);
    Ok(())
}

#[test]
fn self_join_supports_an_optional_foreign_key() -> Result<(), BuildError> {
    let student = vec![v("2"), v("Grace"), v("1")];
    let from = concat!(
        r#"FROM "library"."authors" AS l LEFT JOIN "library"."authors" AS r "#,
        r#"ON l."mentor_id" = r."author_id""#,
    );
    let rows = Author::select(two())?
        .left_join(Author::teacher()?)?
        .run(Dialect::Postgres, |sql, _, _| {
            assert!(sql.contains(from));
            Ok::<_, ()>(vec![
                [student.clone(), ada()].concat(),
                [ada(), vec![None; 3]].concat(),
            ])
        })
        .unwrap();
    assert_eq!(rows[0].1.as_ref().unwrap().key, Id::new(1).unwrap());
    assert!(rows[1].1.is_none());
    Ok(())
}

#[test]
fn malformed_join_rows_fail_closed() -> Result<(), BuildError> {
    for fields in [
        vec![],
        [ada(), vec![v("9"), None, v("moon")]].concat(),
        [ada(), vec![v("9"), v("2"), v("moon")]].concat(),
        [ada(), vec![v("9"), v("1"), v("too long!")]].concat(),
        [vec![None; 3], book()].concat(),
    ] {
        let rows = Author::select(two())?
            .left_join(Author::books()?)?
            .run(Dialect::Postgres, |_, _, _| {
                Ok::<_, ()>(vec![[ada(), book()].concat(), fields.clone()])
            });
        assert!(matches!(rows, Err(FetchError::Decode { row: 1, .. })));
    }
    let q = || {
        Author::select(two())
            .unwrap()
            .inner_join(Author::books().unwrap())
            .unwrap()
    };
    assert!(matches!(
        q().run(Dialect::Postgres, |_, _, _| Ok::<_, ()>(vec![[
            ada(),
            vec![None; 3]
        ]
        .concat()])),
        Err(FetchError::Decode { .. })
    ));
    assert_eq!(
        q().run(Dialect::Postgres, |_, _, _| Ok::<_, ()>(vec![vec![]; 3])),
        Err(FetchError::TooManyRows {
            limit: 2,
            actual: 3
        })
    );
    assert_eq!(
        q().run(Dialect::Postgres, |_, _, _| Err(7)),
        Err(FetchError::Adapter(7))
    );
    Ok(())
}

#[test]
fn both_tables_share_filter_and_order_budgets() -> Result<(), BuildError> {
    let mut scope = Author::select(two())?;
    let id = Id::new(1).unwrap();
    scope.where_in(&Author::key()?, &[id; 14])?;
    for _ in 0..7 {
        scope.order_by(&Author::key()?, Order::Asc)?;
    }
    let mut q = scope.inner_join(Author::books()?)?;
    let unknown = Column::<Book, Id>::new("other")?;
    assert!(matches!(
        q.on(unknown.eq(&id)),
        Err(BuildError::UnknownColumn)
    ));
    assert!(matches!(
        q.order_by(&unknown, Order::Asc),
        Err(BuildError::UnknownColumn)
    ));
    q.on(Book::id()?.gt(&id))?
        .order_by(&Book::id()?, Order::Asc)?;
    assert!(matches!(
        q.on(Book::id()?.gt(&id)),
        Err(BuildError::TooManyBindings)
    ));
    assert!(matches!(
        q.order_by(&Book::id()?, Order::Asc),
        Err(BuildError::TooManyOrderings)
    ));
    q.run(Dialect::Postgres, |sql, params, _| {
        assert!(sql.ends_with(r#"r."id" ASC LIMIT $16"#));
        assert_eq!(params.len(), 16);
        Ok::<_, ()>(vec![])
    })
    .unwrap();
    Ok(())
}

#[test]
fn joins_require_visible_keys_and_a_bounded_combined_width() -> Result<(), BuildError> {
    let narrow = Table::<Author>::new("library", "authors", &["name"])?;
    assert!(matches!(
        Select::new(narrow, two()).left_join(Author::books()?),
        Err(BuildError::UnknownColumn)
    ));
    // 61 projected columns on the left plus three on the right exactly fit.
    #[rustfmt::skip]
    const COLUMNS: &[&str] = &[
        "author_id",
        "f01", "f02", "f03", "f04", "f05", "f06", "f07", "f08", "f09", "f10",
        "f11", "f12", "f13", "f14", "f15", "f16", "f17", "f18", "f19", "f20",
        "f21", "f22", "f23", "f24", "f25", "f26", "f27", "f28", "f29", "f30",
        "f31", "f32", "f33", "f34", "f35", "f36", "f37", "f38", "f39", "f40",
        "f41", "f42", "f43", "f44", "f45", "f46", "f47", "f48", "f49", "f50",
        "f51", "f52", "f53", "f54", "f55", "f56", "f57", "f58", "f59", "f60",
        "overflow",
    ];
    let fits = Table::<Author>::new("library", "authors", &COLUMNS[..61])?;
    assert!(Select::new(fits, two())
        .inner_join(Author::books()?)
        .is_ok());
    let wide = Table::<Author>::new("library", "authors", COLUMNS)?;
    assert!(matches!(
        Select::new(wide, two()).inner_join(Author::books()?),
        Err(BuildError::ColumnCount)
    ));
    Ok(())
}

#[test]
fn null_checks_share_term_limit_and_report_absolute_decode_errors() -> Result<(), BuildError> {
    let mut scope = Author::select(two())?;
    for _ in 0..63 {
        scope.filter(Author::mentor()?.is_null())?;
    }
    let mut query = scope.left_join(Author::books()?)?;
    query.on(Book::writer()?.is_null().negate())?;
    assert!(matches!(
        query.on(Book::writer()?.is_null()),
        Err(BuildError::TooManyFilters)
    ));
    let rows = query.run(Dialect::Postgres, |sql, params, _| {
        assert!(sql.contains(r#"AND NOT (r."author_id" IS NULL) WHERE l."mentor_id" IS NULL"#));
        assert_eq!(params, [b"2"]);
        Ok::<_, ()>(vec![[ada(), vec![v("9"), v("1"), v("too long!")]].concat()])
    });
    assert_eq!(
        rows,
        Err(FetchError::Decode {
            row: 0,
            error: RowError::Invalid {
                column: 5,
                code: FieldCode::TooLong
            }
        })
    );
    Ok(())
}

#[test]
fn lower_equality_keeps_join_aliases_and_bind_order() -> Result<(), BuildError> {
    let mut books = Book::select(two())?;
    books.filter(Book::name()?.eq_lower(&Text::parse(b"O'RING", 8).unwrap()))?;
    let mut query = books.inner_join(Book::author()?)?;
    query.on(Author::name()?.eq_lower(&Text::parse(b"Ada", 8).unwrap()))?;
    query
        .run(Dialect::Postgres, |sql, params, _| {
            assert!(
                sql.ends_with(concat!(
                    r#"AND lower(r."name" COLLATE "C") = lower($1::text COLLATE "C") "#,
                    r#"WHERE lower(l."name" COLLATE "C") = lower($2::text COLLATE "C") LIMIT $3"#,
                )),
                "{sql}"
            );
            assert_eq!(params, [b"Ada".as_slice(), b"O'RING", b"2"]);
            Ok::<_, ()>(vec![])
        })
        .unwrap();
    Ok(())
}
