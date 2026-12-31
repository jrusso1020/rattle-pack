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
    Select::new(fits, two())
        .inner_join(Author::books()?)?
        .run(Dialect::Postgres, |_, _, _| Ok::<_, ()>(vec![]))
        .unwrap();
    let wide = Table::<Author>::new("library", "authors", COLUMNS)?;
    let wide_join = Select::new(wide, two()).inner_join(Author::books()?)?;
    assert_eq!(
        wide_join.run(Dialect::Postgres, |_, _, _| -> Result<RawRows, ()> {
            panic!("too wide")
        }),
        Err(FetchError::Build(BuildError::ColumnCount))
    );
    // The actual projected result still fits.
    let wide = Table::<Author>::new("library", "authors", COLUMNS)?;
    let projected = Select::new(wide, two())
        .inner_join(Author::books()?)?
        .select(Author::key()?, Book::id()?)?;
    let result = projected
        .run(Dialect::Postgres, |sql, _, _| {
            assert!(sql.starts_with(r#"SELECT l."author_id", r."id", r."author_id" FROM "#));
            Ok::<_, ()>(vec![vec![v("1"), v("4"), v("1")]])
        })
        .unwrap();
    assert_eq!(result, [(Id::new(1).unwrap(), Id::new(4).unwrap())]);

    // Both hidden keys count. Sixty fields plus two on the right just fit.
    let join = || {
        let table = Table::<Author>::new("library", "authors", COLUMNS)?;
        Select::new(table, two()).inner_join(Author::books()?)
    };
    let six = |i: usize| {
        let col = |j: usize| Column::<Author, Id>::new(COLUMNS[j]);
        Ok::<_, BuildError>((
            col(i)?,
            col(i + 1)?,
            col(i + 2)?,
            col(i + 3)?,
            col(i + 4)?,
            col(i + 5)?,
        ))
    };
    let sixty = (
        (six(1)?, six(7)?, six(13)?, six(19)?, six(25)?),
        (six(31)?, six(37)?, six(43)?, six(49)?, six(55)?),
    );
    assert!(join()?.select(sixty, (Book::id()?, Book::name()?)).is_ok());
    // A further join needs its own columns and the intermediate book ID.
    let reviews = || join()?.left_join(Book::reviews()?);
    assert_eq!(
        reviews()?
            .select((sixty, Book::name()?), Review::stars()?)
            .err(),
        Some(BuildError::ColumnCount)
    );
    assert!(reviews()?
        .select((Author::key()?, Book::name()?), Review::stars()?)
        .is_ok());
    let extra = Column::<Author, Id>::new("overflow")?;
    assert_eq!(
        join()?
            .select((sixty, extra), (Book::id()?, Book::name()?))
            .err(),
        Some(BuildError::ColumnCount)
    );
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

#[test]
fn related_filters_bind_in_order_and_follow_the_immediate_parent() -> Result<(), BuildError> {
    let mut writers = Author::select(two())?;
    let name = Text::parse(b"Ada's $1", 8).unwrap();
    let title = Book::name()?
        .eq(&name)
        .or(Book::id()?.gt(&Id::new(8).unwrap()))?;
    let books = Author::books()?.exists_where(title)?;
    writers
        .filter(Author::key()?.gt(&Id::new(1).unwrap()))?
        .filter(Author::students()?.exists_where(books)?)?
        .filter(Author::teacher()?.missing()?)?;
    assert_eq!(
        writers.sql(),
        concat!(
            r#"SELECT "author_id", "name", "mentor_id" FROM "library"."authors" WHERE "author_id" > $1 "#,
            r#"AND EXISTS (SELECT 1 FROM "library"."authors" AS "pack.1" WHERE "pack.1"."mentor_id" = "authors"."author_id" "#,
            r#"AND EXISTS (SELECT 1 FROM "public"."books" AS "pack.2" WHERE "pack.2"."author_id" = "pack.1"."author_id" "#,
            r#"AND ("pack.2"."name" = $2 OR "pack.2"."id" > $3))) "#,
            r#"AND NOT (EXISTS (SELECT 1 FROM "library"."authors" AS "pack.1" WHERE "pack.1"."author_id" = "authors"."mentor_id")) LIMIT $4"#
        )
    );
    assert_eq!(
        writers.bind_values(),
        [
            b"1".to_vec(),
            name.into_bytes(),
            b"8".to_vec(),
            b"2".to_vec()
        ]
    );
    Ok(())
}

#[test]
fn related_filters_work_on_both_join_aliases() -> Result<(), BuildError> {
    let mut writers = Author::select(two())?;
    writers.filter(Author::books()?.exists_where(Book::id()?.gt(&Id::new(5).unwrap()))?)?;
    let mut joined = writers.inner_join(Author::books()?)?;
    joined
        .on(Book::author()?.exists_where(Author::name()?.eq(&Text::parse(b"Ada", 8).unwrap()))?)?;
    joined
        .run(Dialect::Postgres, |sql, params, _| {
            assert!(sql.contains(
                r#"WHERE "pack.1"."author_id" = r."author_id" AND "pack.1"."name" = $1)"#
            ));
            assert!(sql
                .contains(r#"WHERE "pack.1"."author_id" = l."author_id" AND "pack.1"."id" > $2)"#));
            assert_eq!(params, [b"Ada".as_slice(), b"5", b"2"]);
            Ok::<_, ()>(vec![])
        })
        .unwrap();
    Ok(())
}

#[test]
fn related_filters_check_both_projections_and_share_outer_limits() -> Result<(), BuildError> {
    let mut narrow = Select::new(
        Table::<Author>::new("library", "authors", &["name"])?,
        two(),
    );
    assert_eq!(
        narrow.filter(Author::books()?.exists()?).err(),
        Some(BuildError::UnknownColumn)
    );
    let unknown = Column::<Book, Id>::new("absent")?.is_null();
    assert_eq!(
        Author::books()?.exists_where(unknown).err(),
        Some(BuildError::UnknownColumn)
    );
    let mut query = Author::select(two())?;
    let full = Book::id()?.is_in(&[Id::new(1).unwrap(); 15])?;
    query.filter(Author::books()?.exists_where(full)?)?;
    assert_eq!(
        query
            .filter(Author::name()?.eq(&Text::parse(b"X", 8).unwrap()))
            .err(),
        Some(BuildError::TooManyBindings)
    );
    assert!(query.sql().ends_with("LIMIT $16"));
    let mut predicate = Author::students()?.exists()?;
    for _ in 1..64 {
        predicate = Author::students()?.exists_where(predicate)?;
    }
    assert_eq!(
        Author::students()?.exists_where(predicate.clone()).err(),
        Some(BuildError::TooManyFilters)
    );
    let mut bounded = Author::select(two())?;
    bounded.filter(predicate)?;
    assert_eq!(
        bounded.filter(Author::mentor()?.is_null()).err(),
        Some(BuildError::TooManyFilters)
    );
    assert!(bounded
        .sql()
        .contains(r#""pack.64"."mentor_id" = "pack.63"."author_id""#));
    Ok(())
}

#[test]
fn correlated_filters_resolve_the_immediate_alias_and_keep_local_binds() -> Result<(), BuildError> {
    let name = Text::parse(b"Ada's $1", 8).unwrap();
    let earlier = Book::writer()?.eq_outer(Book::writer()?).and(
        Book::id()?
            .lt_outer(Book::id()?)
            .or(Book::name()?.eq(&name))?,
    )?;
    let mut writers = Author::select(two())?;
    writers.filter(Author::books()?.exists_where(earlier.exists()?.negate())?)?;
    let mut joined = writers.inner_join(Author::books()?)?;
    joined.on(Author::name()?
        .eq_outer(Book::name()?)
        .and(Author::key()?.gt(&Id::new(4).unwrap()))?
        .exists()?)?;
    joined.run(Dialect::Postgres, |sql, params, _| {
        assert!(sql.contains(concat!(
            r#"AND EXISTS (SELECT 1 FROM "library"."authors" AS "pack.1" WHERE "#,
            r#"("pack.1"."name" = r."name" AND "pack.1"."author_id" > $1)) "#,
            r#"WHERE EXISTS (SELECT 1 FROM "public"."books" AS "pack.1" WHERE "pack.1"."author_id" = l."author_id" "#,
            r#"AND NOT (EXISTS (SELECT 1 FROM "public"."books" AS "pack.2" WHERE "#,
            r#"("pack.2"."author_id" = "pack.1"."author_id" AND ("pack.2"."id" < "pack.1"."id" OR "pack.2"."name" = $2))))) LIMIT $3"#
        )), "{sql}");
        assert_eq!(params, [b"4".as_slice(), b"Ada's $1", b"2"]);
        Ok::<_, ()>(vec![])
    }).unwrap();
    Ok(())
}

#[test]
fn correlations_validate_each_scope_before_changing_the_query() -> Result<(), BuildError> {
    let hidden = Column::<Book, Id>::new("absent")?;
    assert_eq!(
        hidden.eq_outer(Author::key()?).exists().err(),
        Some(BuildError::UnknownColumn)
    );
    let mut query = Select::new(
        Table::<Author>::new("library", "authors", &["name"])?,
        two(),
    );
    let before = query.sql();
    let wrong = Book::name()?
        .eq_outer(Author::name()?)
        .or(Book::writer()?.eq_outer(Author::key()?).negate())?
        .exists()?;
    assert_eq!(query.filter(wrong).err(), Some(BuildError::UnknownColumn));
    assert_eq!(query.sql(), before);
    let mut matched = Book::name()?.eq_outer(Author::name()?);
    for _ in 1..64 {
        matched = matched.and(Book::id()?.gt_outer(Author::key()?))?;
    }
    assert_eq!(matched.exists().err(), Some(BuildError::TooManyFilters));
    Ok(())
}

#[test]
fn projected_subqueries_share_parameters_and_qualify_correlated_rows() -> Result<(), BuildError> {
    let mut matches = Book::select(two())?;
    matches
        .eq(&Book::name()?, &Text::parse(b"$2", 8).unwrap())?
        .order_by(&Book::id()?, Order::Desc)?;
    let latest = matches.correlate(Book::writer()?.eq_outer(Author::key()?))?;
    let mut authors = Author::select(two())?;
    authors
        .gt(&Author::key()?, &Id::new(1).unwrap())?
        .filter(Author::name()?.in_query(latest, Book::name()?)?)?
        .lt(&Author::key()?, &Id::new(7).unwrap())?;
    assert_eq!(
        authors.sql(),
        concat!(
            r#"SELECT "author_id", "name", "mentor_id" FROM "library"."authors" WHERE "author_id" > $1 "#,
            r#"AND "authors"."name" IN (SELECT "pack.1"."name" FROM "public"."books" AS "pack.1" "#,
            r#"WHERE "pack.1"."name" = $2 AND "pack.1"."author_id" = "authors"."author_id" "#,
            r#"ORDER BY "id" DESC LIMIT $3) AND "author_id" < $4 LIMIT $5"#
        )
    );
    assert_eq!(
        authors.bind_values(),
        [
            b"1".to_vec(),
            b"$2".to_vec(),
            b"2".to_vec(),
            b"7".to_vec(),
            b"2".to_vec()
        ]
    );
    Ok(())
}

#[test]
fn projected_subqueries_check_width_columns_and_limit_bindings() -> Result<(), BuildError> {
    let id = Book::id()?;
    let key = Author::key()?;
    assert_eq!(
        key.eq_query(Book::select(two())?, id).err(),
        Some(BuildError::ScalarLimit)
    );
    let narrow = Select::new(Table::<Book>::new("public", "books", &["name"])?, two());
    assert_eq!(
        key.in_query(narrow, id).err(),
        Some(BuildError::UnknownColumn)
    );
    let mut inner = Book::select(two())?;
    inner.where_in(&id, &[Id::new(1).unwrap(); 15])?;
    assert_eq!(
        key.in_query(inner, id).err(),
        Some(BuildError::TooManyBindings)
    );
    let mut outer = Select::new(
        Table::<Author>::new("library", "authors", &["name"])?,
        two(),
    );
    let linked = Book::select(two())?.correlate(Book::writer()?.eq_outer(key))?;
    assert_eq!(
        outer
            .filter(Author::name()?.in_query(linked, Book::name()?)?)
            .err(),
        Some(BuildError::UnknownColumn)
    );
    let mut inner = Book::select(PageLimit::new(1).unwrap())?;
    inner.where_in(&id, &[Id::new(1).unwrap(); 14])?;
    let mut query = Author::select(two())?;
    query.filter(key.gt_query(inner, id)?)?;
    assert!(query.sql().ends_with("LIMIT $15) LIMIT $16"));
    assert_eq!(
        query
            .filter(key.lt_query(Book::select(PageLimit::new(1).unwrap())?, id)?)
            .err(),
        Some(BuildError::TooManyBindings)
    );
    Ok(())
}

#[test]
fn projected_join_binds_on_before_where_and_checks_hidden_keys() -> Result<(), BuildError> {
    let mut source = Book::select(two())?.page_by(Book::id()?, Order::Asc, Id::new(4))?;
    source.filter(Book::name()?.eq(&Text::parse(b"$1'", 8).unwrap()))?;
    let mut q = source.inner_join(Book::author()?)?;
    q.on(Author::name()?.eq(&Text::parse(b"Ada", 8).unwrap()))?
        .order_by(&Author::key()?, Order::Desc)?;
    let query = q.select((Book::name()?, Book::id()?), Author::name()?)?;
    let rows = query.run(Dialect::Postgres, |sql, params, cap| {
        let expected = concat!(
            r#"SELECT l."name", l."id", l."author_id", r."name", r."author_id" "#,
            r#"FROM "public"."books" AS l INNER JOIN "library"."authors" AS r "#,
            r#"ON l."author_id" = r."author_id" AND r."name" = $1 "#,
            r#"WHERE l."id" > $2 AND l."name" = $3 ORDER BY l."id" ASC, r."author_id" DESC LIMIT $4"#
        );
        assert_eq!(sql, expected);
        assert_eq!(params, [b"Ada".as_slice(), b"4", b"$1'", b"2"]);
        assert_eq!(cap, 2);
        Ok::<_, ()>(vec![vec![v("$1'"), v("9"), v("1"), v("Ada"), v("1")]])
    }).unwrap();
    let ((title, book), author) = &rows[0];
    assert_eq!(title.as_bytes(), b"$1'");
    assert_eq!(book.get(), 9);
    assert_eq!(author.as_bytes(), b"Ada");
    Ok(())
}

#[test]
fn projected_left_join_distinguishes_absence_from_a_matched_null() -> Result<(), BuildError> {
    let query = Author::select(two())?
        .left_join(Author::teacher()?)?
        .select(Author::mentor()?.optional(), Author::mentor()?.optional())?;
    let rows = query
        .run(Dialect::Postgres, |sql, _, _| {
            assert!(sql.starts_with(r#"SELECT l."mentor_id", r."mentor_id", r."author_id" FROM "#));
            Ok::<_, ()>(vec![vec![v("1"), None, v("1")], vec![None, None, None]])
        })
        .unwrap();
    assert_eq!(rows, [(Id::new(1), Some(None)), (None, None)]);
    Ok(())
}

#[test]
fn projected_rows_reject_corruption_at_the_wire_column() -> Result<(), BuildError> {
    let q = || {
        Author::select(two())?
            .left_join(Author::books()?)?
            .select(Author::key()?, Book::name()?)
    };
    for (fields, error) in [
        (
            vec![v("1"), v("short")],
            RowError::FieldCount {
                expected: 3,
                actual: 2,
            },
        ),
        (vec![v("1"), v("x"), None], RowError::Null { column: 2 }),
        (vec![v("1"), None, v("1")], RowError::Null { column: 1 }),
        (
            vec![v("1"), v("x"), v("2")],
            RowError::Invalid {
                column: 2,
                code: FieldCode::InvalidValue,
            },
        ),
        (
            vec![v("1"), v("123456789"), v("1")],
            RowError::Invalid {
                column: 1,
                code: FieldCode::TooLong,
            },
        ),
    ] {
        assert_eq!(
            q()?.run(Dialect::Postgres, |_, _, _| Ok::<_, ()>(vec![
                vec![v("1"), None, None],
                fields.clone()
            ])),
            Err(FetchError::Decode { row: 1, error })
        );
    }
    assert_eq!(
        q()?.run(Dialect::Postgres, |_, _, _| Ok::<_, ()>(vec![vec![]; 3])),
        Err(FetchError::TooManyRows {
            limit: 2,
            actual: 3
        })
    );
    let inner = Author::select(two())?
        .inner_join(Author::books()?)?
        .select(Author::key()?, Book::name()?)?;
    assert_eq!(
        inner.run(Dialect::Postgres, |_, _, _| Ok::<_, ()>(vec![vec![
            v("1"),
            None,
            None
        ]])),
        Err(FetchError::Decode {
            row: 0,
            error: RowError::Null { column: 2 }
        })
    );
    Ok(())
}

#[test]
fn joined_fields_require_visible_columns_and_matching_nullability() -> Result<(), BuildError> {
    let q = || Author::select(two())?.left_join(Author::books()?);
    assert_eq!(
        q()?.select(Author::mentor()?, Book::id()?).err(),
        Some(BuildError::ProjectionNullability {
            column: "mentor_id"
        })
    );
    assert_eq!(
        q()?.select(Author::key()?, Book::name()?.optional()).err(),
        Some(BuildError::ProjectionNullability { column: "name" })
    );
    assert_eq!(
        q()?.select(Author::key()?, Column::<Book, Id>::new("absent")?)
            .err(),
        Some(BuildError::UnknownColumn)
    );
    assert_eq!(
        q()?.select((Author::key()?, Author::key()?), Book::id()?)
            .err(),
        Some(BuildError::DuplicateColumn)
    );
    Ok(())
}

model! {
    #[derive(Debug, PartialEq, Eq)]
    struct Review("reviews") {
        book: Id => "book_id",
        stars: Id,
    }
}
associations! { has_many Book::reviews(id) => Review::volume(book); }

#[test]
fn joined_path_orders_all_bindings_and_validates_hidden_keys() -> Result<(), BuildError> {
    let mut authors = Author::select(two())?.page_by(Author::key()?, Order::Desc, Id::new(9))?;
    authors.filter(Author::mentor()?.is_null())?;
    let mut books = authors.left_join(Author::books()?)?;
    books
        .on(Book::name()?.eq(&Text::parse(b"$1", 8).unwrap()))?
        .order_by(&Book::id()?, Order::Asc)?;
    let mut reviews = books.left_join(Book::reviews()?)?;
    reviews
        .on(Review::stars()?.gt(&Id::new(3).unwrap()))?
        .order_by(&Review::stars()?, Order::Desc)?;
    let query = reviews.select((Author::name()?, Book::name()?), Review::stars()?)?;
    let expected = concat!(
        r#"SELECT l."name", l."author_id", r."name", r."author_id", r."id", j2."stars", j2."book_id" "#,
        r#"FROM "library"."authors" AS l LEFT JOIN "public"."books" AS r ON l."author_id" = r."author_id" AND r."name" = $1 "#,
        r#"LEFT JOIN "public"."reviews" AS j2 ON r."id" = j2."book_id" AND j2."stars" > $2 "#,
        r#"WHERE l."author_id" < $3 AND l."mentor_id" IS NULL ORDER BY l."author_id" DESC, r."id" ASC, j2."stars" DESC LIMIT $4"#
    );
    let rows = query
        .run(Dialect::Postgres, |sql, params, cap| {
            assert_eq!(sql, expected);
            assert_eq!(params, [b"$1".as_slice(), b"3", b"9", b"2"]);
            assert_eq!(cap, 2);
            Ok::<_, ()>(vec![
                vec![v("Ada"), v("1"), v("$1"), v("1"), v("7"), v("4"), v("7")],
                vec![v("Bob"), v("2"), None, None, None, None, None],
            ])
        })
        .unwrap();
    assert_eq!(rows[0].1, Id::new(4));
    let ((_, book), review) = &rows[1];
    assert!(book.is_none() && review.is_none());
    Ok(())
}

#[test]
fn joined_path_supports_siblings_when_the_first_match_is_missing() -> Result<(), BuildError> {
    let mut first = Author::select(two())?.left_join(Author::books()?)?;
    first.on(Book::id()?.eq(&Id::new(1).unwrap()))?;
    let mut second = first.left_join_from_source(Author::books()?)?;
    second.on(Book::id()?.eq(&Id::new(9).unwrap()))?;
    let rows = second
        .run(Dialect::Postgres, |sql, params, _| {
            assert!(sql.contains(r#"AS j2 ON l."author_id" = j2."author_id" AND j2."id" = $2"#));
            assert_eq!(params, [b"1".as_slice(), b"9", b"2"]);
            Ok::<_, ()>(vec![[ada(), vec![None; 3], book()].concat()])
        })
        .unwrap();
    let ((a, missing), other) = &rows[0];
    assert!(missing.is_none());
    assert_eq!(other.as_ref().unwrap().writer, Some(a.key));
    Ok(())
}

#[test]
fn joined_path_rejects_orphans_wrong_keys_and_bad_late_fields() -> Result<(), BuildError> {
    let q = || {
        Author::select(two())?
            .left_join(Author::books()?)?
            .left_join(Book::reviews()?)
    };
    for (b, r, err) in [
        (
            vec![None; 3],
            vec![v("9"), v("1")],
            RowError::Null { column: 3 },
        ),
        (
            book(),
            vec![v("7"), v("1")],
            RowError::Invalid {
                column: 6,
                code: FieldCode::InvalidValue,
            },
        ),
        (book(), vec![v("9"), None], RowError::Null { column: 7 }),
    ] {
        assert_eq!(
            q()?.run(Dialect::Postgres, |_, _, _| Ok::<_, ()>(vec![[
                ada(),
                b.clone(),
                r.clone()
            ]
            .concat()])),
            Err(FetchError::Decode { row: 0, error: err })
        );
    }
    let inner = Author::select(two())?
        .left_join(Author::books()?)?
        .inner_join(Book::reviews()?)?;
    assert_eq!(
        inner.run(Dialect::Postgres, |_, _, _| Ok::<_, ()>(vec![[
            ada(),
            book(),
            vec![None; 2]
        ]
        .concat()])),
        Err(FetchError::Decode {
            row: 0,
            error: RowError::Null { column: 6 }
        })
    );
    assert_eq!(
        q()?.run(Dialect::Postgres, |_, _, _| Ok::<_, ()>(vec![vec![]; 3])),
        Err(FetchError::TooManyRows {
            limit: 2,
            actual: 3
        })
    );
    Ok(())
}

#[test]
fn joined_path_repeats_an_association_and_shares_all_limits() -> Result<(), BuildError> {
    let id = Id::new(1).unwrap();
    let mut root = Author::select(two())?;
    root.eq(&Author::key()?, &id)?;
    let mut books = root.inner_join(Author::books()?)?;
    books.on(Book::id()?.is_in(&[id; 13])?)?;
    let mut author = books.inner_join(Book::author()?)?;
    author.on(Author::key()?.eq(&id))?;
    let mut more = author.inner_join(Author::books()?)?;
    assert_eq!(
        more.on(Book::id()?.eq(&id)).err(),
        Some(BuildError::TooManyBindings)
    );
    assert_eq!(
        more.order_by(&Column::<Book, Id>::new("gone")?, Order::Asc)
            .err(),
        Some(BuildError::UnknownColumn)
    );
    for _ in 0..8 {
        more.order_by(&Book::id()?, Order::Asc)?;
    }
    assert_eq!(
        more.order_by(&Book::id()?, Order::Asc).err(),
        Some(BuildError::TooManyOrderings)
    );
    let rows = more
        .run(Dialect::Postgres, |sql, params, _| {
            assert!(sql.contains(r#"AS j3 ON j2."author_id" = j3."author_id""#));
            assert!(sql.ends_with(" LIMIT $16"));
            assert_eq!(params.len(), 16);
            Ok::<_, ()>(vec![[ada(), book(), ada(), book()].concat()])
        })
        .unwrap();
    assert_eq!(rows[0].1.id.get(), 9);
    Ok(())
}

#[test]
fn sibling_key_added_to_root_shifts_hidden_offsets_and_keeps_null_fields() -> Result<(), BuildError>
{
    let joined = Book::select(two())?
        .left_join(Book::author()?)?
        .inner_join_from_source(Book::reviews()?)?;
    let query = joined.select(
        (Book::name()?, Author::mentor()?.optional()),
        Review::stars()?,
    )?;
    let rows = query
        .run(Dialect::Postgres, |sql, _, _| {
            let prefix = concat!(
                r#"SELECT l."name", l."author_id", l."id", r."mentor_id", r."author_id", "#,
                r#"j2."stars", j2."book_id" FROM "#
            );
            assert!(sql.starts_with(prefix));
            assert!(sql.contains(r#"AS j2 ON l."id" = j2."book_id""#));
            Ok::<_, ()>(vec![
                vec![v("A"), v("1"), v("9"), None, v("1"), v("3"), v("9")],
                vec![v("B"), None, v("7"), None, None, v("5"), v("7")],
            ])
        })
        .unwrap();
    let ((_, matched), _) = &rows[0];
    let ((_, missing), stars) = &rows[1];
    assert_eq!(*matched, Some(None));
    assert_eq!(*missing, None);
    assert_eq!(stars.get(), 5);
    Ok(())
}

#[test]
fn path_rejects_incorrect_source_before_io_and_qualifies_nested_filters() -> Result<(), BuildError>
{
    let books = Table::<Book>::new("public", "books", &["author_id"])?;
    let join = Select::new(books, two()).inner_join(Book::author()?)?;
    assert_eq!(
        join.inner_join_from_source(Book::reviews()?).err(),
        Some(BuildError::UnknownColumn)
    );
    let mut authors = Author::select(two())?
        .inner_join(Author::books()?)?
        .left_join(Book::author()?)?;
    authors.on(Author::books()?.exists_where(Book::name()?.eq(&Text::parse(b"Z", 8).unwrap()))?)?;
    authors
        .run(Dialect::Postgres, |sql, params, _| {
            assert!(sql.contains(
                r#"WHERE "pack.1"."author_id" = j2."author_id" AND "pack.1"."name" = $1"#
            ));
            assert_eq!(params, [b"Z", b"2"]);
            Ok::<_, ()>(vec![])
        })
        .unwrap();
    Ok(())
}

#[test]
fn joined_page_hides_parent_sort_and_child_cursor_columns() -> Result<(), BuildError> {
    let build = || {
        let mut authors = Author::select(two())?;
        authors.order_by(&Author::name()?, Order::Desc)?;
        authors
            .join_per_parent(
                Author::books()?,
                Book::select(two())?,
                Book::id()?,
                Order::Asc,
            )?
            .select(Author::key()?, Book::name()?)
    };
    let row = |name, key| vec![v("4"), v(name), v("book"), v("4"), v(key)];
    let result = build()?
        .run(Dialect::Postgres, |sql, _, _| {
            assert!(sql.starts_with(
                r#"SELECT l."author_id", l."name", r."name", r."author_id", r."id" FROM "#
            ));
            assert!(sql.ends_with(r#"ORDER BY l."name" DESC, l."author_id" ASC, r."id" ASC"#));
            Ok::<_, ()>(vec![row("Ada", "1"), row("Ada", "2")])
        })
        .unwrap();
    assert_eq!(result[0].record.get(), 4);
    assert_eq!(result[0].children.len(), 2);
    let broken = build()?.run(Dialect::Postgres, |_, _, _| {
        Ok::<_, ()>(vec![row("Ada", "1"), row("Max", "2")])
    });
    assert!(matches!(broken, Err(FetchError::InvalidCursor { row: 1 })));
    let broken = build()?.run(Dialect::Postgres, |_, _, _| {
        Ok::<_, ()>(vec![row("Ada", "bad")])
    });
    assert!(matches!(
        broken,
        Err(FetchError::Decode {
            row: 0,
            error: RowError::Invalid { column: 4, .. }
        })
    ));
    assert!(matches!(
        Author::select(two())?.join_per_parent(
            Author::books()?,
            Book::select(two())?,
            Book::writer()?,
            Order::Asc
        ),
        Err(BuildError::NullableCursor)
    ));
    Ok(())
}

#[test]
fn recursive_projection_shares_scope_and_checks_depth() -> Result<(), BuildError> {
    let mut authors = Author::select(two())?;
    authors.eq(&Author::name()?, &Text::parse(b"A'$1", 8).unwrap())?;
    let query = authors
        .recursive(Author::students()?, Id::new(3).unwrap(), 63)?
        .select(Author::name()?)?;
    let result = query.run(Dialect::Postgres, |sql, params, cap| {
        assert_eq!(cap, 2);
        assert_eq!(params, [b"A'$1".as_slice(), b"3", b"1", b"2"]);
        assert!(!sql.contains("A'$1"));
        assert_eq!(sql.matches(r#""name" = $1"#).count(), 1);
        assert!(sql.contains(r#"CYCLE "author_id""#));
        Ok::<_, ()>(vec![vec![v("A'$1"), v("0")], vec![v("A'$1"), v("2")]])
    });
    assert!(matches!(
        result,
        Err(FetchError::Decode {
            row: 1,
            error: RowError::Invalid { column: 1, .. }
        })
    ));
    Ok(())
}

#[test]
fn recursive_links_validate_source_dialect_depth_and_shared_budget() -> Result<(), BuildError> {
    let root = Id::new(3).unwrap();
    let up = || Author::select(two())?.recursive(Author::teacher()?, root, 2);
    assert_eq!(
        up()?
            .run::<(), _>(Dialect::Sqlite, |_, _, _| unreachable!())
            .err(),
        Some(FetchError::Build(BuildError::UnsupportedDialect))
    );
    assert_eq!(
        Author::select(two())?
            .recursive(Author::students()?, root, 64)
            .err(),
        Some(BuildError::RecursiveDepth)
    );
    let mut full = Author::select(two())?;
    full.where_in(&Author::key()?, &[root; 14])?;
    assert_eq!(
        full.recursive(Author::students()?, root, 1).err(),
        Some(BuildError::TooManyBindings)
    );
    let other = Table::<Author>::new("library", "other", &["author_id", "name", "mentor_id"])?;
    assert_eq!(
        Select::new(other, two())
            .recursive(Author::teacher()?, root, 1)
            .err(),
        Some(BuildError::JoinSource)
    );
    Ok(())
}

#[test]
fn mysql_left_join_quotes_aliases_and_binds_on_before_scope() -> Result<(), BuildError> {
    let mut source = Author::select(PageLimit::new(8).unwrap())?;
    source.filter(Author::key()?.lt(&Id::new(4).unwrap()))?;
    source.order_by(&Author::key()?, Order::Asc)?;
    let mut joined = source.left_join(Author::books()?)?;
    joined.on(Book::name()?.eq(&Text::parse(b"$1'", 8).unwrap()))?;
    joined.order_by(&Book::id()?, Order::Asc)?;
    joined.run(Dialect::Mysql,|sql,values,cap| {
        assert_eq!(sql,concat!("SELECT l.`author_id`, l.`name`, l.`mentor_id`, r.`id`, r.`author_id`, r.`name` ",
            "FROM `library`.`authors` AS l LEFT JOIN `public`.`books` AS r ON l.`author_id` = r.`author_id` ",
            "AND r.`name` = ? WHERE l.`author_id` < ? ORDER BY l.`author_id` ASC, r.`id` ASC LIMIT ?"));
        assert_eq!(values,[b"$1'".as_slice(),b"4".as_slice(),b"8".as_slice()]);
        assert_eq!(cap,8);
        Ok::<_,()>(vec![])
    }).unwrap();
    Ok(())
}

#[test]
fn mysql_join_rejects_unsupported_on_and_null_order_before_io() -> Result<(), BuildError> {
    let mut unsupported = Author::select(two())?.inner_join(Author::books()?)?;
    unsupported.on(Book::name()?.ilike(LikePattern::Contains(&Text::parse(b"x", 8).unwrap()))?)?;
    assert!(matches!(
        unsupported.run::<(), _>(Dialect::Mysql, |_, _, _| panic!(
            "unsupported ON performed I/O"
        )),
        Err(FetchError::Build(BuildError::UnsupportedDialect))
    ));
    let mut ordering = Author::select(two())?.left_join(Author::books()?)?;
    ordering.order_by(&Book::id()?, Order::AscNullsFirst)?;
    assert!(matches!(
        ordering.run::<(), _>(Dialect::Mysql, |_, _, _| panic!(
            "unsupported order performed I/O"
        )),
        Err(FetchError::Build(BuildError::UnsupportedDialect))
    ));
    Ok(())
}

#[test]
fn mysql_nested_join_is_rejected_before_io() -> Result<(), BuildError> {
    let nested = Author::select(two())?
        .left_join(Author::books()?)?
        .left_join(Book::author()?)?;
    assert!(matches!(
        nested.run::<(), _>(Dialect::Mysql, |_, _, _| panic!(
            "nested MySQL join performed I/O"
        )),
        Err(FetchError::Build(BuildError::UnsupportedDialect))
    ));
    Ok(())
}
