use super::{associations, model, BuildError, Id, PageLimit, PreloadError, RawRows, Uuid};

model! {
    struct Member("members") { id: Id }
}

model! {
    struct Card("cards") { owner: Id => "member_id", number: Id }
}

model! {
    struct Book("books") { owner: Option<Id> => "holder_id" }
}

associations! {
    has_one Member::card(id) => Card::member(owner);
    has_many Member::books(id) => Book::reader(owner?);
}

fn id(n: i64) -> Id {
    Id::new(n).unwrap()
}
fn one() -> PageLimit {
    PageLimit::new(1).unwrap()
}
fn no_io(_: &str, _: &[&[u8]], _: usize) -> Result<RawRows, ()> {
    panic!("no query expected")
}

#[test]
fn one_to_one_uses_a_sentinel_row_and_preserves_parent_order() -> Result<(), BuildError> {
    let members = [
        Member { id: id(7) },
        Member { id: id(8) },
        Member { id: id(9) },
    ];
    let card = Member::card()?;
    let loaded = card
        .preload_many(&members, Card::select(one())?, |sql, values, cap| {
            assert_eq!(cap, 4);
            assert_eq!(values, [b"7", b"8", b"9", b"4"]);
            assert!(sql.ends_with(r#"WHERE "member_id" IN ($1, $2, $3) LIMIT $4"#));
            Ok::<_, ()>(vec![
                vec![Some(b"9".to_vec()), Some(b"90".to_vec())],
                vec![Some(b"7".to_vec()), Some(b"70".to_vec())],
            ])
        })
        .unwrap();
    assert_eq!(loaded[0].as_ref().unwrap().number, id(70));
    assert!(loaded[1].is_none());
    assert_eq!(loaded[2].as_ref().unwrap().number, id(90));
    let duplicate = card.preload(&members[1], Card::select(one())?, |_, _, cap| {
        assert_eq!(cap, 2);
        Ok::<_, ()>(vec![
            vec![Some(b"8".to_vec()), Some(b"1".to_vec())],
            vec![Some(b"8".to_vec()), Some(b"2".to_vec())],
        ])
    });
    assert!(matches!(
        duplicate,
        Err(PreloadError::MultipleChildren { parent: 0 })
    ));
    assert!(card
        .preload_many(&[], Card::select(one())?, no_io)
        .unwrap()
        .is_empty());
    let large: Vec<_> = (1..=16).map(|n| Member { id: id(n) }).collect();
    assert!(matches!(
        card.preload_many(&large, Card::select(one())?, no_io),
        Err(PreloadError::TooManyParents { max: 15 })
    ));
    Ok(())
}

#[test]
fn absent_keys_cost_no_slots_and_present_keys_must_resolve() -> Result<(), BuildError> {
    let reader = Book::reader()?;
    let empty = [Book { owner: None }, Book { owner: None }];
    let loaded = reader
        .preload_many(&empty, Member::select(one())?, no_io)
        .unwrap();
    assert!(loaded.parents.is_empty());
    assert_eq!(loaded.child_to_parent, [None, None]);
    let books = [
        Book { owner: None },
        Book { owner: Some(id(3)) },
        Book { owner: None },
        Book { owner: Some(id(4)) },
        Book { owner: Some(id(3)) },
    ];
    let page = PageLimit::new(2).unwrap();
    let loaded = reader
        .preload_many(&books, Member::select(page)?, |_, values, _| {
            assert_eq!(values, [b"3", b"4", b"2"]);
            Ok::<_, ()>(vec![vec![Some(b"4".to_vec())], vec![Some(b"3".to_vec())]])
        })
        .unwrap();
    assert_eq!(
        loaded.child_to_parent,
        [None, Some(1), None, Some(0), Some(1)]
    );
    assert!(matches!(
        reader.preload_many(&books, Member::select(one())?, no_io),
        Err(PreloadError::ParentLimitTooSmall {
            required: 2,
            limit: 1
        })
    ));
    let missing = reader.preload_many(&books, Member::select(page)?, |_, _, _| {
        Ok::<_, ()>(vec![vec![Some(b"3".to_vec())]])
    });
    assert!(matches!(
        missing,
        Err(PreloadError::MissingParent { child: 3 })
    ));
    let unexpected =
        Member::books()?.preload(&Member { id: id(3) }, Book::select(one())?, |_, _, _| {
            Ok::<_, ()>(vec![vec![None]])
        });
    assert!(matches!(
        unexpected,
        Err(PreloadError::UnexpectedChild { row: 0 })
    ));
    Ok(())
}

model! { struct Title("titles") { id: Id } }
model! { struct Reading("readings") { reader_id: Id, title_id: Id } }

associations! {
    has_many Member::readings(id) => Reading::reader(reader_id);
    has_many Title::readings(id) => Reading::title(title_id);
}

#[test]
fn through_shares_targets_and_keeps_first_link_order_with_two_queries() -> Result<(), BuildError> {
    let members = [
        Member { id: id(2) },
        Member { id: id(3) },
        Member { id: id(1) },
    ];
    let list = Member::readings()?.through(Reading::title()?);
    let mut calls = 0;
    let links = Reading::select(PageLimit::new(8).unwrap())?;
    let titles = Title::select(PageLimit::new(2).unwrap())?;
    let result = list
        .preload_many(&members, links, titles, |sql, params, cap| {
            calls += 1;
            if calls == 1 {
                assert!(sql.contains(r#""reader_id" IN ($1, $2, $3)"#));
                assert_eq!(params, [b"2", b"3", b"1", b"8"]);
                assert_eq!(cap, 8);
                Ok::<_, ()>(vec![
                    vec![Some(b"1".to_vec()), Some(b"8".to_vec())],
                    vec![Some(b"2".to_vec()), Some(b"9".to_vec())],
                    vec![Some(b"2".to_vec()), Some(b"8".to_vec())],
                    vec![Some(b"2".to_vec()), Some(b"9".to_vec())],
                ])
            } else {
                assert!(sql.contains(r#""id" IN ($1, $2)"#));
                assert_eq!(params, [b"9", b"8", b"2"]);
                assert_eq!(cap, 2);
                Ok(vec![vec![Some(b"8".to_vec())], vec![Some(b"9".to_vec())]])
            }
        })
        .unwrap();
    assert_eq!(calls, 2);
    assert_eq!(result.targets().len(), 2);
    let first = result.get(id(2)).unwrap();
    assert_eq!(first.len(), 2);
    assert_eq!(first[0].id, id(9));
    assert_eq!(first[1].id, id(8));
    assert_eq!(result.get(id(1)).unwrap()[0].id, id(8));
    assert!(result.get(id(3)).unwrap().is_empty());
    assert!(result.get(id(4)).is_none());
    Ok(())
}

#[test]
fn through_skips_empty_batches_and_rejects_missing_targets() -> Result<(), BuildError> {
    let list = Member::readings()?.through(Reading::title()?);
    let empty = list
        .preload_many(&[], Reading::select(one())?, Title::select(one())?, no_io)
        .unwrap();
    assert!(empty.targets().is_empty());
    let members = [Member { id: id(1) }];
    let mut calls = 0;
    let empty = list
        .preload_many(
            &members,
            Reading::select(one())?,
            Title::select(one())?,
            |_, _, _| {
                calls += 1;
                Ok::<_, ()>(vec![])
            },
        )
        .unwrap();
    assert_eq!(calls, 1);
    assert!(empty.get(id(1)).unwrap().is_empty());
    let missing = list.preload_many(
        &members,
        Reading::select(one())?,
        Title::select(one())?,
        |sql, _, _| {
            if sql.contains("readings") {
                Ok::<_, ()>(vec![vec![Some(b"1".to_vec()), Some(b"5".to_vec())]])
            } else {
                Ok(vec![])
            }
        },
    );
    assert!(matches!(
        missing,
        Err(PreloadError::MissingParent { child: 0 })
    ));
    Ok(())
}

mod eager {
    use super::*;
    use crate::{Dialect, FetchError, Order, ReadQuery, RowError};

    model! { struct Loan("loans") { id: Id, holder: Option<Id> => "member_id" } }
    model! { struct Copy("library", "copies") {
        id: Id, reader: Id => "reader_id", score: i64 => "pack_rank",
    } }
    associations! {
        has_many Member::copies(id) => Copy::borrower(reader);
        has_many Copy::events(id) => Reading::copy(title_id);
        has_many Member::loans(id) => Loan::member(holder?);
        has_many Loan::events(id) => Reading::loan(title_id);
    }

    fn v(n: i64) -> Option<Vec<u8>> {
        Some(n.to_string().into_bytes())
    }

    fn page() -> PageLimit {
        PageLimit::new(64).unwrap()
    }

    #[test]
    fn joined_page_keeps_ties_and_empty_groups_in_one_round_trip() -> Result<(), BuildError> {
        let mut root = Member::select(PageLimit::new(3).unwrap())?;
        root.gt(&Member::id()?, &id(4))?;
        let mut children = Copy::select(PageLimit::new(2).unwrap())?;
        children.gt(&Copy::score()?, &0)?;
        let mut query = root.join_per_parent(
            Member::copies()?,
            children,
            (Copy::score()?, Copy::id()?),
            (Order::Desc, Order::Asc),
        )?;
        query.after(id(5), (9, id(10)))?.after(id(7), (4, id(14)))?;
        let result = query.select(Member::id()?, Copy::id()?)?.run(Dialect::Postgres, |sql, params, cap| {
            assert_eq!(cap,6);
            assert!(sql.contains(r#"ORDER BY "id" ASC LIMIT $2) AS l LEFT JOIN LATERAL"#),"{sql}");
            assert!(sql.contains(r#"WHERE r."reader_id" = l."id" AND r."pack_rank" > $3"#),"{sql}");
            assert!(sql.ends_with(r#"ORDER BY r."pack_rank" DESC, r."id" ASC LIMIT $12) AS r ON TRUE ORDER BY l."id" ASC, r."pack_rank" DESC, r."id" ASC"#),"{sql}");
            assert_eq!(params, [b"4".as_slice(), b"3", b"0", b"5", b"9", b"9", b"10", b"7", b"4", b"4", b"14", b"2"]);
            Ok::<_,()>(vec![vec![v(5),v(11),v(5),v(9)],vec![v(5),v(12),v(5),v(9)],vec![v(6),None,None,None],vec![v(7),v(2),v(7),v(3)]])
        }).unwrap();
        assert_eq!(result.len(), 3);
        assert_eq!(result[0].children, [id(11), id(12)]);
        assert_eq!(result[1].record, id(6));
        assert!(result[1].children.is_empty());
        assert_eq!(result[2].children, [id(2)]);
        Ok(())
    }

    #[test]
    fn joined_page_rejects_bad_limits_order_and_dialect_before_io() -> Result<(), BuildError> {
        let query = |limit, key| {
            Member::select(page())?.join_per_parent(
                Member::copies()?,
                Copy::select(limit)?,
                key,
                Order::Asc,
            )
        };
        assert!(matches!(
            query(page(), Copy::id()?),
            Err(BuildError::PageBudget { .. })
        ));
        assert!(matches!(
            query(one(), Copy::reader()?),
            Err(BuildError::PreloadOrder)
        ));
        let mut q = query(one(), Copy::id()?)?;
        for n in 1..=7 {
            q.after(id(n), id(8))?;
        }
        assert!(matches!(
            q.after(id(1), id(9)),
            Err(BuildError::DuplicateCursor)
        ));
        assert!(matches!(
            q.after(id(8), id(9)),
            Err(BuildError::TooManyBindings)
        ));
        q.run(Dialect::Postgres, |_, p, _| {
            assert_eq!(p.len(), 16);
            Ok::<_, ()>(vec![])
        })
        .unwrap();
        assert!(matches!(
            query(one(), Copy::id()?)?.run(Dialect::Sqlite, no_io),
            Err(FetchError::Build(BuildError::UnsupportedDialect))
        ));
        Ok(())
    }

    #[test]
    fn joined_page_checks_groups_and_hidden_keys() -> Result<(), BuildError> {
        let build = || {
            Member::select(PageLimit::new(2).unwrap())?.join_per_parent(
                Member::loans()?,
                Loan::select(PageLimit::new(2).unwrap())?,
                Loan::id()?,
                Order::Asc,
            )
        };
        let loan = |owner, key| vec![v(owner), v(key), v(owner)];
        let empty = vec![v(1), None, None];
        for rows in [
            vec![loan(1, 1)],
            vec![loan(1, 2), loan(1, 2)],
            vec![loan(1, 3), loan(1, 2)],
            vec![loan(1, 2), loan(1, 3), loan(1, 4)],
            vec![loan(1, 2), loan(2, 2), loan(1, 3)],
            vec![loan(1, 2), loan(2, 2), loan(3, 2)],
            vec![empty.clone(), loan(1, 2)],
            vec![loan(1, 2), empty],
        ] {
            let mut q = build()?;
            q.after(id(1), id(1))?;
            assert!(matches!(
                q.run(Dialect::Postgres, |_, _, _| Ok::<_, ()>(rows.clone())),
                Err(FetchError::InvalidCursor { .. })
            ));
        }
        assert!(matches!(
            build()?.run(Dialect::Postgres, |_, _, _| Ok::<_, ()>(vec![vec![
                v(1),
                v(2),
                v(3)
            ]])),
            Err(FetchError::Decode {
                row: 0,
                error: RowError::Invalid { column: 2, .. }
            })
        ));
        let mut ordered = Loan::select(one())?;
        ordered.order_by(&Loan::id()?, Order::Desc)?;
        assert!(matches!(
            Member::select(one())?.join_per_parent(
                Member::loans()?,
                ordered,
                Loan::id()?,
                Order::Asc
            ),
            Err(BuildError::CursorOrder)
        ));
        let other = crate::Table::<Loan>::new("other", "loans", &["id", "member_id"])?;
        assert!(matches!(
            Member::select(one())?.join_per_parent(
                Member::loans()?,
                crate::Select::new(other, one()),
                Loan::id()?,
                Order::Asc
            ),
            Err(BuildError::JoinSource)
        ));
        Ok(())
    }

    #[test]
    fn joined_page_checks_optional_uuid_links_and_descending_points() -> Result<(), BuildError> {
        let owner = Uuid::from_bytes([7; 16]);
        let copy = Uuid::from_bytes([1; 16]);
        let value = |key: Uuid| Some(key.to_string().into_bytes());
        let mut q = Edition::select(one())?.join_per_parent(
            Edition::copies()?,
            CopyRecord::select(one())?,
            CopyRecord::id()?,
            Order::Desc,
        )?;
        q.after(owner, Uuid::from_bytes([2; 16]))?;
        let rows = q
            .run(Dialect::Postgres, |_, _, _| {
                Ok::<_, ()>(vec![vec![value(owner), value(copy), value(owner)]])
            })
            .unwrap();
        assert_eq!(rows[0].record.id, owner);
        assert_eq!(rows[0].children[0].id, copy);
        Ok(())
    }

    #[test]
    fn filtered_levels_preserve_scope_parent_order_and_empty_groups() -> Result<(), BuildError> {
        let mut loans = Loan::select(page())?;
        loans.filter(Loan::id()?.lt(&id(10)).or(Loan::id()?.gt(&id(20)))?)?;
        loans.order_by(&Loan::id()?, Order::Desc)?;
        let mut events = Reading::select(page())?;
        events.gt(&Reading::reader_id()?, &id(3))?;
        events.order_by(&Reading::reader_id()?, Order::Asc)?;
        let query = Member::select(page())?
            .preload(Member::loans()?, loans.preload(Loan::events()?, events));
        let mut calls = 0;
        let result = query.run(Dialect::Postgres, |sql, params, cap| {
            calls += 1;
            assert_eq!(cap,64);
            match calls {
                1 => Ok::<_, ()>(vec![vec![v(2)],vec![v(3)],vec![v(1)]]),
                2 => {
                    let condition = concat!(
                        r#"WHERE ("id" < $1 OR "id" > $2) AND "member_id" = ANY($3::bigint[]) "#,
                        r#"ORDER BY "id" DESC LIMIT $4"#,
                    );
                    assert!(sql.ends_with(condition), "{sql}");
                    assert_eq!(params,[b"10".as_slice(),b"20",b"{2,3,1}",b"64"]);
                    Ok(vec![vec![v(23),v(1)],vec![v(9),v(2)],vec![v(5),v(1)]])
                }
                3 => {
                    let condition = concat!(
                        r#"WHERE "reader_id" > $1 AND "title_id" = ANY($2::bigint[]) "#,
                        r#"ORDER BY "reader_id" ASC LIMIT $3"#,
                    );
                    assert!(sql.ends_with(condition), "{sql}");
                    assert_eq!(params,[b"3".as_slice(),b"{9,23,5}",b"64"]);
                    Ok(vec![vec![v(4),v(5)],vec![v(6),v(9)],vec![v(8),v(5)]])
                }
                _ => panic!("unexpected query"),
            }
        }).unwrap();
        assert_eq!(calls, 3);
        assert_eq!(result.len(), 3);
        assert_eq!(result[0].record.id, id(2));
        assert_eq!(result[0].children[0].record.id, id(9));
        assert_eq!(result[0].children[0].children[0].reader_id, id(6));
        assert!(result[1].children.is_empty());
        assert_eq!(result[2].children[0].record.id, id(23));
        assert!(result[2].children[0].children.is_empty());
        let rows = &result[2].children[1].children;
        assert_eq!(
            rows.iter().map(|r| r.reader_id).collect::<Vec<_>>(),
            [id(4), id(8)]
        );
        Ok(())
    }

    #[test]
    fn number_of_queries_depends_on_depth_and_empty_levels() -> Result<(), BuildError> {
        for (parents, loans, expected) in
            [(0, 0, 1), (5, 0, 2), (1, 1, 3), (15, 15, 3), (64, 64, 3)]
        {
            let children = Loan::select(page())?.preload(Loan::events()?, Reading::select(page())?);
            let query = Member::select(page())?.preload(Member::loans()?, children);
            let mut calls = 0;
            let result = query
                .run(Dialect::Postgres, |_, params, _| {
                    calls += 1;
                    if calls > 1 {
                        assert_eq!(params.len(), 2);
                    }
                    match calls {
                        1 => Ok::<_, ()>((1..=parents).map(|i| vec![v(i)]).collect()),
                        2 => Ok((1..=loans).map(|i| vec![v(100 + i), v(i)]).collect()),
                        3 => Ok((1..=loans).map(|i| vec![v(i), v(100 + i)]).collect()),
                        _ => panic!("extra query"),
                    }
                })
                .unwrap();
            assert_eq!(calls, expected);
            assert_eq!(result.len(), parents as usize);
            for node in result {
                if loans == 0 {
                    assert!(node.children.is_empty());
                } else {
                    assert_eq!(node.children[0].children[0].reader_id, node.record.id);
                }
            }
        }
        Ok(())
    }

    #[test]
    fn eager_reads_stop_at_the_first_invalid_relationship() -> Result<(), BuildError> {
        for (roots, children, depth, calls_expected, expected) in [
            (
                vec![vec![v(1)], vec![v(1)]],
                vec![],
                1,
                1,
                PreloadError::DuplicateRequestedParent { index: 1 },
            ),
            (
                vec![vec![v(1)]],
                vec![vec![v(2), None]],
                1,
                2,
                PreloadError::UnexpectedChild { row: 0 },
            ),
            (
                vec![vec![v(1)]],
                vec![vec![v(2), v(3)]],
                1,
                2,
                PreloadError::UnexpectedChild { row: 0 },
            ),
            (
                vec![vec![v(1)]],
                vec![vec![v(2), v(1)], vec![v(2), v(1)]],
                2,
                2,
                PreloadError::DuplicateRequestedParent { index: 1 },
            ),
        ] {
            let loans = Loan::select(page())?.preload(Loan::events()?, Reading::select(page())?);
            let query = Member::select(page())?.preload(Member::loans()?, loans);
            let mut calls = 0;
            let failure = query.run(Dialect::Postgres, |_, _, _| {
                calls += 1;
                match calls {
                    1 => Ok::<_, ()>(roots.clone()),
                    2 => Ok(children.clone()),
                    _ => panic!("must stop before loading unrelated descendants"),
                }
            });
            assert_eq!(calls, calls_expected);
            assert_eq!(
                failure.err(),
                Some(FetchError::Preload {
                    depth,
                    error: Box::new(expected)
                })
            );
        }
        Ok(())
    }

    #[test]
    fn leaf_failure_discards_all_groups_and_preserves_depth_and_cause() -> Result<(), BuildError> {
        for (response, error) in [
            (
                Ok(vec![vec![v(1), v(3)]]),
                PreloadError::UnexpectedChild { row: 0 },
            ),
            (
                Ok(vec![vec![v(1)]]),
                PreloadError::Fetch(FetchError::Decode {
                    row: 0,
                    error: RowError::FieldCount {
                        expected: 2,
                        actual: 1,
                    },
                }),
            ),
            (
                Ok(vec![vec![v(1), v(2)]; 2]),
                PreloadError::Fetch(FetchError::TooManyRows {
                    limit: 1,
                    actual: 2,
                }),
            ),
            (
                Err("lost"),
                PreloadError::Fetch(FetchError::Adapter("lost")),
            ),
        ] {
            let loans = Loan::select(page())?.preload(Loan::events()?, Reading::select(one())?);
            let query = Member::select(page())?.preload(Member::loans()?, loans);
            let mut calls = 0;
            let result = query.run(Dialect::Postgres, |_, _, cap| {
                calls += 1;
                match calls {
                    1 => Ok(vec![vec![v(1)]]),
                    2 => Ok(vec![vec![v(2), v(1)]]),
                    3 => {
                        assert_eq!(cap, 1);
                        response.clone()
                    }
                    _ => panic!("unexpected retry"),
                }
            });
            assert_eq!(
                result.err(),
                Some(FetchError::Preload {
                    depth: 2,
                    error: Box::new(error)
                })
            );
            assert_eq!(calls, 3);
        }
        Ok(())
    }

    #[test]
    fn association_scope_shares_limits_and_uses_the_driver_dialect() -> Result<(), BuildError> {
        let key = id(i64::MAX);
        for (dialect, slots) in [(Dialect::Postgres, 14), (Dialect::Sqlite, 13)] {
            let mut loans = Loan::select(one())?;
            loans.where_in(&Loan::id()?, &vec![id(7); slots])?;
            let q = Member::select(page())?.preload(Member::loans()?, loans);
            let mut calls = 0;
            let result = q
                .run(dialect, |sql, params, cap| {
                    calls += 1;
                    if calls == 1 {
                        return Ok::<_, ()>(vec![vec![v(1)], vec![v(key.get())]]);
                    }
                    assert_eq!(params.len(), 16);
                    assert_eq!(cap, 1);
                    match dialect {
                        Dialect::Mysql => {
                            unreachable!("this test iterates PostgreSQL and SQLite only")
                        }
                        Dialect::Postgres => {
                            assert!(sql.ends_with(r#""member_id" = ANY($15::bigint[]) LIMIT $16"#));
                            assert_eq!(params[14], b"{1,9223372036854775807}");
                        }
                        Dialect::Sqlite => {
                            assert!(sql.ends_with(r#""member_id" IN (?14, ?15) LIMIT ?16"#));
                            assert_eq!(params[14], b"9223372036854775807");
                        }
                    }
                    Ok(vec![vec![v(7), v(key.get())]])
                })
                .unwrap();
            assert_eq!(calls, 2);
            assert!(result[0].children.is_empty());
            assert_eq!(result[1].children[0].id, id(7));
        }
        for expected in [BuildError::TooManyBindings, BuildError::TooManyFilters] {
            let mut loans = Loan::select(one())?;
            if expected == BuildError::TooManyBindings {
                loans.where_in(&Loan::id()?, &[key; 15])?;
            } else {
                for _ in 0..64 {
                    loans.is_not_null(&Loan::id()?)?;
                }
            }
            let q = Member::select(page())?.preload(Member::loans()?, loans);
            let mut calls = 0;
            let result = q.run(Dialect::Postgres, |_, _, _| {
                calls += 1;
                Ok::<_, ()>(vec![vec![v(1)]])
            });
            assert_eq!(calls, 1);
            assert_eq!(
                result.err(),
                Some(FetchError::Preload {
                    depth: 1,
                    error: Box::new(PreloadError::Build(expected))
                })
            );
        }
        Ok(())
    }

    #[test]
    fn per_parent_ranks_filtered_rows_then_restores_parent_order() -> Result<(), FetchError<()>> {
        let copies = Member::copies()?;
        let mut loans = Copy::select(PageLimit::new(2).unwrap())?;
        loans.filter(Copy::score()?.gt(&10).or(Copy::score()?.eq(&4))?)?;
        loans.order_by(&Copy::score()?, Order::Desc)?;
        let nested = loans.preload_per_parent(
            Copy::events()?,
            Reading::select(one())?,
            Reading::reader_id()?,
            Order::Desc,
        )?;
        let query =
            Member::select(page())?.preload_per_parent(copies, nested, Copy::id()?, Order::Asc)?;
        let mut calls = 0;
        let rows = query.run(Dialect::Postgres, |sql, params, cap| {
            calls += 1;
            match calls {
                1 => Ok::<_, ()>(vec![vec![v(2)], vec![v(3)], vec![v(1)]]),
                2 => {
                    assert_eq!(cap, 6);
                    assert_eq!(params, [b"10".as_slice(), b"4", b"{2,3,1}", b"2"]);
                    assert_eq!(sql, concat!(
                        r#"SELECT "id", "reader_id", "pack_rank" FROM (SELECT "id", "reader_id", "pack_rank", "#,
                        r#"ROW_NUMBER() OVER (PARTITION BY "reader_id" ORDER BY "pack_rank" DESC, "id" ASC) AS "pack.rank" "#,
                        r#"FROM "library"."copies" WHERE ("pack_rank" > $1 OR "pack_rank" = $2) AND "reader_id" = ANY($3::bigint[])) "#,
                        r#"AS ranked WHERE "pack.rank" <= $4 ORDER BY "reader_id", "pack.rank""#,
                    ));
                    Ok(vec![vec![v(5),v(1),v(21)],vec![v(7),v(1),v(21)],vec![v(9),v(2),v(4)]])
                }
                3 => {
                    assert_eq!(cap, 3);
                    assert_eq!(params, [b"{9,5,7}".as_slice(), b"1"]);
                    assert!(sql.contains(r#"PARTITION BY "title_id" ORDER BY "reader_id" DESC"#));
                    Ok(vec![vec![v(31),v(7)],vec![v(42),v(9)]])
                }
                _ => panic!("unexpected query"),
            }
        })?;
        assert_eq!(calls, 3);
        assert_eq!(rows[0].children[0].children[0].reader_id, id(42));
        assert!(rows[1].children.is_empty());
        assert_eq!(rows[2].children[0].record.id, id(5));
        assert!(rows[2].children[0].children.is_empty());
        assert_eq!(rows[2].children[1].children[0].reader_id, id(31));
        Ok(())
    }

    #[test]
    fn per_parent_fails_before_reading_unsafe_or_excess_descendants() -> Result<(), BuildError> {
        for (dialect, count, response, cause, expected_calls) in [
            (
                Dialect::Postgres,
                33,
                vec![],
                PreloadError::TooManyParents { max: 32 },
                1,
            ),
            (
                Dialect::Postgres,
                2,
                vec![vec![v(1), v(2)], vec![v(3), v(2)], vec![v(5), v(2)]],
                PreloadError::ChildLimitExceeded {
                    parent: 1,
                    limit: 2,
                },
                2,
            ),
            (
                Dialect::Postgres,
                1,
                vec![vec![v(9), v(1)]; 3],
                PreloadError::Fetch(FetchError::TooManyRows {
                    limit: 2,
                    actual: 3,
                }),
                2,
            ),
            (
                Dialect::Postgres,
                1,
                vec![vec![v(9), v(7)]],
                PreloadError::UnexpectedChild { row: 0 },
                2,
            ),
        ] {
            let loans = Loan::select(PageLimit::new(2).unwrap())?
                .preload(Loan::events()?, Reading::select(page())?);
            let query = Member::select(page())?.preload_per_parent(
                Member::loans()?,
                loans,
                Loan::id()?,
                Order::Desc,
            )?;
            let mut calls = 0;
            let result = query.run(dialect, |_, _, _| {
                calls += 1;
                match calls {
                    1 => Ok::<_, ()>((1..=count).map(|n| vec![v(n)]).collect()),
                    2 => Ok(response.clone()),
                    _ => panic!("unexpected descendant query"),
                }
            });
            assert_eq!(calls, expected_calls);
            assert_eq!(
                result.err(),
                Some(FetchError::Preload {
                    depth: 1,
                    error: Box::new(cause)
                })
            );
        }
        Ok(())
    }

    #[test]
    fn per_parent_budget_uses_actual_rows_and_preserves_all_filter_slots(
    ) -> Result<(), FetchError<()>> {
        for parents in [0, 1, 32] {
            let mut loans = Loan::select(PageLimit::new(2).unwrap())?;
            loans.where_in(&Loan::id()?, &(1..=14).map(id).collect::<Vec<_>>())?;
            let query = Member::select(page())?.preload_per_parent(
                Member::loans()?,
                loans,
                Loan::id()?,
                Order::Asc,
            )?;
            let mut calls = 0;
            let rows = query.run(Dialect::Postgres, |sql, params, cap| {
                calls += 1;
                if calls == 1 {
                    return Ok::<_, ()>((1..=parents).map(|n| vec![v(n)]).collect());
                }
                assert_eq!(cap, parents as usize * 2);
                assert_eq!(params.len(), 16);
                assert_eq!(params[15], b"2");
                assert!(sql.contains(r#"ANY($15::bigint[])) AS ranked WHERE "pack.rank" <= $16"#));
                Ok((1..=parents)
                    .flat_map(|p| [vec![v(2), v(p)], vec![v(3), v(p)]])
                    .collect())
            })?;
            assert_eq!(calls, if parents == 0 { 1 } else { 2 });
            assert_eq!(rows.len(), parents as usize);
            assert!(rows.iter().all(|r| r.children.len() == 2));
        }
        Ok(())
    }

    #[test]
    fn per_parent_and_shared_pages_compose_in_both_directions() -> Result<(), FetchError<()>> {
        for rank_loans in [true, false] {
            let events = Reading::select(one())?;
            let loans = Loan::select(one())?;
            let readers = Member::select(page())?;
            let query = if rank_loans {
                let loans = loans.preload(Loan::events()?, events);
                readers.preload_per_parent(Member::loans()?, loans, Loan::id()?, Order::Desc)?
            } else {
                let loans = loans.preload_per_parent(
                    Loan::events()?,
                    events,
                    Reading::reader_id()?,
                    Order::Asc,
                )?;
                readers.preload(Member::loans()?, loans)
            };
            let mut calls = 0;
            let rows = query.run(Dialect::Postgres, |sql, _, cap| {
                calls += 1;
                match calls {
                    1 => Ok::<_, ()>(vec![vec![v(1)], vec![v(2)]]),
                    2 => {
                        assert_eq!(sql.contains("ROW_NUMBER"), rank_loans);
                        assert_eq!(cap, if rank_loans { 2 } else { 1 });
                        Ok(vec![vec![v(7), v(1)]])
                    }
                    3 => {
                        assert_eq!(sql.contains("ROW_NUMBER"), !rank_loans);
                        Ok(vec![vec![v(3), v(7)]])
                    }
                    _ => panic!("unexpected query"),
                }
            })?;
            assert_eq!(calls, 3);
            assert_eq!(rows[0].children[0].children[0].reader_id, id(3));
            assert!(rows[1].children.is_empty());
        }
        Ok(())
    }

    #[test]
    fn per_parent_requires_a_distinct_non_null_final_key() -> Result<(), BuildError> {
        let build = |loans, key| {
            Member::select(page())?.preload_per_parent(Member::loans()?, loans, key, Order::Desc)
        };
        let loans = || Loan::select(one());
        let mut ordered = loans()?;
        ordered.order_by(&Loan::id()?, Order::Asc)?;
        assert_eq!(
            build(ordered, Loan::id()?).err(),
            Some(BuildError::PreloadOrder)
        );
        assert_eq!(
            build(loans()?, Loan::id()?.nullable()).err(),
            Some(BuildError::PreloadOrder)
        );
        assert_eq!(
            build(loans()?, crate::Column::new("member_id")?).err(),
            Some(BuildError::PreloadOrder)
        );
        assert_eq!(
            build(loans()?, crate::Column::new("missing")?).err(),
            Some(BuildError::UnknownColumn)
        );
        let mut full = loans()?;
        for _ in 0..8 {
            full.order_by(&Loan::holder()?, Order::Asc)?;
        }
        assert_eq!(
            build(full, Loan::id()?).err(),
            Some(BuildError::TooManyOrderings)
        );
        Ok(())
    }

    #[test]
    fn self_associations_use_the_immediate_parent_page_at_each_depth() -> Result<(), FetchError<()>>
    {
        model! { struct Person("people") { id: Id, manager: Option<Id> => "manager_id" } }
        associations! { has_many Person::reports(id) => Person::supervisor(manager?); }
        let leaf = Person::select(page())?;
        let team = Person::select(page())?
            .preload(Person::reports()?, leaf)
            .with_inverse();
        let groups = Person::select(page())?.preload(Person::reports()?, team);
        let division = Person::select(page())?
            .preload(Person::reports()?, groups)
            .with_inverse();
        let mut calls = 0;
        let rows = division.run(Dialect::Postgres, |_, params, _| {
            calls += 1;
            match calls {
                1 => Ok::<_, ()>(vec![vec![v(1), None]]),
                2 => {
                    assert_eq!(params[0], b"{1}");
                    Ok(vec![vec![v(2), v(1)], vec![v(3), v(1)]])
                }
                3 => {
                    assert_eq!(params[0], b"{2,3}");
                    Ok(vec![vec![v(4), v(3)]])
                }
                4 => {
                    assert_eq!(params[0], b"{4}");
                    Ok(vec![vec![v(5), v(4)]])
                }
                _ => panic!("unexpected query"),
            }
        })?;
        assert_eq!(calls, 4);
        let managers = &rows[0].children;
        use std::sync::Arc;
        assert!(managers[0].record.children.is_empty());
        for manager in managers {
            assert!(Arc::ptr_eq(&manager.parent, &rows[0].record));
        }
        let team = &managers[1].record.children[0];
        assert_eq!(team.record.id, id(4));
        assert_eq!(team.children[0].record.id, id(5));
        assert!(Arc::ptr_eq(&team.record, &team.children[0].parent));
        let owner = Arc::downgrade(&team.record);
        drop(rows);
        assert!(owner.upgrade().is_none());
        Ok(())
    }

    #[test]
    fn ranked_preload_sql_and_frontier_bounds() -> Result<(), BuildError> {
        for dialect in [Dialect::Sqlite, Dialect::Mysql] {
            for (ids, limit, scope) in [
                (vec![9, 8, 4], 1, true),
                (vec![], 1, true),
                (vec![1, 1], 1, false),
                ((1..=15).collect(), 1, true),
                (vec![1, 2], 33, false),
            ] {
                let mut children = Copy::select(PageLimit::new(limit).unwrap())?;
                if scope {
                    children.filter(Copy::score()?.eq(&7))?;
                    children.order_by(&Copy::score()?, Order::Asc)?;
                }
                let query = Member::select(page())?.preload_per_parent(
                    Member::copies()?,
                    children,
                    Copy::id()?,
                    Order::Asc,
                )?;
                let valid = ids == vec![9, 8, 4];
                let mut calls = 0;
                let result=query.run(dialect,|sql,params,cap| {
                calls+=1;
                if calls==1 {return Ok::<_,()>(ids.iter().map(|n|vec![v(*n)]).collect());}
                assert!(valid,"invalid ranked frontier performed child I/O");
                assert_eq!(cap,3);
                if dialect == Dialect::Mysql {
                    assert_eq!(sql,"SELECT `id`, `reader_id`, `pack_rank` FROM (SELECT `id`, `reader_id`, `pack_rank`, ROW_NUMBER() OVER (PARTITION BY `reader_id` ORDER BY `pack_rank` ASC, `id` ASC) AS `pack.rank` FROM `library`.`copies` WHERE `pack_rank` = ? AND `reader_id` IN (?, ?, ?)) AS ranked WHERE `pack.rank` <= CAST(? AS UNSIGNED) ORDER BY `reader_id`, `pack.rank`");
                } else {
                assert!(sql.contains("ROW_NUMBER() OVER (PARTITION BY \"reader_id\" ORDER BY \"pack_rank\" ASC, \"id\" ASC)"));
                assert!(sql.contains("\"reader_id\" IN (?2, ?3, ?4)"));
                assert!(sql.contains("\"pack.rank\" <= CAST(?5 AS INTEGER)"));
                }
                assert_eq!(params,[b"7".as_slice(),b"9".as_slice(),b"8".as_slice(),b"4".as_slice(),b"1".as_slice()]);
                Ok(vec![vec![v(200),v(9),v(7)],vec![v(100),v(8),v(7)]])
            });
                if valid {
                    let rows = result.unwrap();
                    assert_eq!(calls, 2);
                    assert_eq!(rows[0].children[0].id, id(200));
                    assert_eq!(rows[1].children[0].id, id(100));
                    assert!(rows[2].children.is_empty());
                } else {
                    assert_eq!(calls, 1);
                    if ids.is_empty() {
                        assert!(result.unwrap().is_empty());
                    } else {
                        assert!(result.is_err());
                    }
                }
            }
        }
        Ok(())
    }
}

mod singular {
    use super::*;
    use crate::{Dialect, FetchError, Order, ReadQuery};
    use std::sync::Arc;

    fn page() -> PageLimit {
        PageLimit::new(64).unwrap()
    }
    fn v(n: i64) -> Option<Vec<u8>> {
        Some(n.to_string().into_bytes())
    }

    #[test]
    fn borrowers_share_their_nested_card_and_keep_empty_slots() -> Result<(), FetchError<()>> {
        let mut cards = Card::select(one())?;
        cards.gt(&Card::number()?, &id(4))?;
        let members = Member::select(one())?.preload(Member::card()?, cards);
        let books = Book::select(page())?.preload(Book::reader()?, members);
        let mut calls = 0;
        let rows = books.run(Dialect::Postgres, |sql, params, cap| {
            calls += 1;
            match calls {
                1 => Ok::<_, ()>(vec![vec![v(8)], vec![None], vec![v(9)], vec![v(8)]]),
                2 => {
                    assert_eq!(params, [b"{8,9}".as_slice(), b"3"]);
                    assert_eq!(cap, 3);
                    assert!(sql.ends_with(r#"WHERE "id" = ANY($1::bigint[]) LIMIT $2"#));
                    Ok(vec![vec![v(9)], vec![v(8)]])
                }
                3 => {
                    assert_eq!(params, [b"4".as_slice(), b"{9,8}", b"3"]);
                    assert!(sql.ends_with(
                        r#"WHERE "number" > $1 AND "member_id" = ANY($2::bigint[]) LIMIT $3"#
                    ));
                    Ok(vec![vec![v(8), v(5)]])
                }
                _ => panic!("unexpected query"),
            }
        })?;
        assert_eq!(calls, 3);
        let first = rows[0].parent.as_ref().unwrap();
        assert_eq!(first.record.id, id(8));
        assert_eq!(first.child.as_ref().unwrap().number, id(5));
        assert!(rows[1].parent.is_none());
        assert!(rows[2].parent.as_ref().unwrap().child.is_none());
        assert!(Arc::ptr_eq(first, rows[3].parent.as_ref().unwrap()));
        Ok(())
    }

    #[test]
    fn one_then_required_parent_then_many_only_follow_present_rows() -> Result<(), FetchError<()>> {
        let members = Member::select(one())?.preload(Member::books()?, Book::select(page())?);
        let cards = Card::select(one())?.preload(Card::member()?, members);
        let readers = Member::select(page())?.preload(Member::card()?, cards);
        let mut calls = 0;
        let rows = readers.run(Dialect::Postgres, |_, params, _| {
            calls += 1;
            match calls {
                1 => Ok::<_, ()>(vec![vec![v(3)], vec![v(1)], vec![v(2)]]),
                2 => Ok(vec![vec![v(2), v(7)], vec![v(3), v(8)]]),
                3 => {
                    assert_eq!(params[0], b"{3,2}");
                    Ok(vec![vec![v(2)], vec![v(3)]])
                }
                4 => {
                    assert_eq!(params[0], b"{2,3}");
                    Ok(vec![vec![v(3)]])
                }
                _ => panic!("unexpected query"),
            }
        })?;
        assert_eq!(calls, 4);
        assert_eq!(rows[0].child.as_ref().unwrap().parent.children.len(), 1);
        assert!(rows[1].child.is_none());
        assert!(rows[2].child.as_ref().unwrap().parent.children.is_empty());
        Ok(())
    }

    #[test]
    fn touches_no_deeper_tables_for_empty_edges() -> Result<(), FetchError<()>> {
        let mut calls = 0;
        let members = Member::select(one())?.preload(Member::card()?, Card::select(one())?);
        let books = Book::select(page())?.preload(Book::reader()?, members);
        let rows = books.run(Dialect::Postgres, |_, _, _| {
            calls += 1;
            Ok::<_, ()>(vec![vec![None]; 4])
        })?;
        assert_eq!(calls, 1);
        assert!(rows.iter().all(|row| row.parent.is_none()));
        let cards = Card::select(one())?.preload(Card::member()?, Member::select(one())?);
        let readers = Member::select(page())?.preload(Member::card()?, cards);
        let mut calls = 0;
        let rows = readers.run(Dialect::Postgres, |_, _, _| {
            calls += 1;
            Ok::<_, ()>(if calls == 1 { vec![vec![v(7)]] } else { vec![] })
        })?;
        assert_eq!(calls, 2);
        assert!(rows[0].child.is_none());
        Ok(())
    }

    #[test]
    fn present_keys_must_resolve_to_exactly_one_parent_before_the_next_level(
    ) -> Result<(), BuildError> {
        for (response, cause) in [
            (vec![], PreloadError::MissingParent { child: 1 }),
            (vec![vec![v(7)]], PreloadError::UnexpectedParent { row: 0 }),
            (
                vec![vec![v(3)]; 2],
                PreloadError::DuplicateReturnedParent { row: 1 },
            ),
            (
                vec![vec![v(3)]; 3],
                PreloadError::Fetch(FetchError::TooManyRows {
                    limit: 2,
                    actual: 3,
                }),
            ),
        ] {
            let mut members = Member::select(one())?;
            members.gt(&Member::id()?, &id(2))?;
            let members = members.preload(Member::card()?, Card::select(one())?);
            let books = Book::select(page())?.preload(Book::reader()?, members);
            let mut calls = 0;
            let result = books.run(Dialect::Postgres, |sql, params, cap| {
                calls += 1;
                match calls {
                    1 => Ok::<_, ()>(vec![vec![None], vec![v(3)], vec![v(3)]]),
                    2 => {
                        assert_eq!(cap, 2);
                        assert!(sql
                            .ends_with(r#"WHERE "id" > $1 AND "id" = ANY($2::bigint[]) LIMIT $3"#));
                        assert_eq!(params, [b"2".as_slice(), b"{3}", b"2"]);
                        Ok(response.clone())
                    }
                    _ => panic!("parent lookup failed"),
                }
            });
            assert_eq!(
                result.err(),
                Some(FetchError::Preload {
                    depth: 1,
                    error: Box::new(cause)
                })
            );
            assert_eq!(calls, 2);
        }
        Ok(())
    }

    #[test]
    fn invalid_grandchild_is_reported_at_its_depth() -> Result<(), BuildError> {
        for (response, cause) in [
            (
                Ok(vec![vec![v(9), v(3)]]),
                PreloadError::UnexpectedChild { row: 0 },
            ),
            (
                Ok(vec![vec![v(4), v(1)], vec![v(4), v(2)]]),
                PreloadError::MultipleChildren { parent: 0 },
            ),
            (
                Err("disconnected"),
                PreloadError::Fetch(FetchError::Adapter("disconnected")),
            ),
        ] {
            let nested = Member::select(one())?.preload(Member::card()?, Card::select(one())?);
            let books = Book::select(page())?.preload(Book::reader()?, nested);
            let mut calls = 0;
            let result = books.run(Dialect::Postgres, |_, _, _| {
                calls += 1;
                match calls {
                    1 | 2 => Ok(vec![vec![v(4)]]),
                    3 => response.clone(),
                    _ => panic!("unexpected retry"),
                }
            });
            assert_eq!(calls, 3);
            assert_eq!(
                result.err(),
                Some(FetchError::Preload {
                    depth: 2,
                    error: Box::new(cause)
                })
            );
        }
        Ok(())
    }

    #[test]
    fn singular_queries_obey_parameter_and_key_bounds() -> Result<(), BuildError> {
        let mut members = Member::select(page())?;
        members.where_in(&Member::id()?, &[id(2); 15])?;
        let books = Book::select(page())?.preload(Book::reader()?, members);
        let mut calls = 0;
        let result = books.run(Dialect::Postgres, |_, _, _| {
            calls += 1;
            Ok::<_, ()>(vec![vec![v(2)]])
        });
        assert_eq!(calls, 1);
        assert_eq!(
            result.err(),
            Some(FetchError::Preload {
                depth: 1,
                error: Box::new(PreloadError::Build(BuildError::TooManyBindings))
            })
        );

        let mut cards = Card::select(one())?;
        cards.where_in(&Card::number()?, &[id(3); 14])?;
        let readers = Member::select(page())?.preload(Member::card()?, cards);
        let mut calls = 0;
        let rows = readers
            .run(Dialect::Postgres, |sql, params, cap| {
                calls += 1;
                if calls == 1 {
                    return Ok::<_, ()>((1..=63).map(|n| vec![v(n)]).collect());
                }
                assert_eq!(cap, 64);
                assert!(sql.ends_with("ANY($15::bigint[]) LIMIT $16"));
                assert_eq!(params.len(), 16);
                Ok(vec![vec![v(63), v(3)]])
            })
            .unwrap();
        assert_eq!(calls, 2);
        assert!(rows[0].child.is_none());
        assert_eq!(rows[62].child.as_ref().unwrap().number, id(3));
        Ok(())
    }

    #[test]
    fn inverse_lookup_deduplicates_keys_before_using_sqlite_slots() -> Result<(), FetchError<()>> {
        let books = Book::select(page())?.preload(Book::reader()?, Member::select(one())?);
        let mut calls = 0;
        let rows = books.run(Dialect::Sqlite, |sql, params, _| {
            calls += 1;
            if calls == 1 {
                return Ok::<_, ()>(vec![vec![v(2)]; 64]);
            }
            assert!(sql.ends_with(r#"WHERE "id" IN (?1) LIMIT ?2"#));
            assert_eq!(params, [b"2", b"2"]);
            Ok(vec![vec![v(2)]])
        })?;
        assert_eq!(calls, 2);
        assert!(Arc::ptr_eq(
            rows[0].parent.as_ref().unwrap(),
            rows[63].parent.as_ref().unwrap()
        ));
        Ok(())
    }

    #[test]
    fn full_page_surfaces_duplicates_before_following_any_parent() -> Result<(), BuildError> {
        let mut cards = Card::select(one())?;
        cards.order_by(&Card::number()?, Order::Asc)?;
        let cards = cards.preload(Card::member()?, Member::select(page())?);
        let readers = Member::select(page())?.preload(Member::card()?, cards);
        let mut calls = 0;
        let error = readers.run(Dialect::Postgres, |sql, params, cap| {
            calls+=1;
            assert_eq!(cap,64);
            match calls {
                1 => Ok::<_, ()>((1..=64).map(|n|vec![v(n)]).collect()),
                2 => {
                    assert_eq!(params.len(),2);
                    assert_eq!(params[1],b"64");
                    assert!(sql.ends_with(r#"ORDER BY COUNT(*) OVER (PARTITION BY "member_id") DESC, "member_id" LIMIT $2"#),"{sql}");
                    Ok(vec![vec![v(64),v(64)],vec![v(64),v(65)]])
                }
                _ => panic!("unexpected descendant query"),
            }
        });
        assert_eq!(calls, 2);
        assert_eq!(
            error.err(),
            Some(FetchError::Preload {
                depth: 1,
                error: Box::new(PreloadError::MultipleChildren { parent: 63 })
            })
        );
        Ok(())
    }
}

mod siblings {
    use super::*;
    use crate::{Dialect, FetchError, Order, ReadQuery, WithRelations};

    fn v(n: i64) -> Option<Vec<u8>> {
        Some(n.to_string().into_bytes())
    }
    fn page() -> PageLimit {
        PageLimit::new(10).unwrap()
    }

    #[test]
    fn inverse_siblings_share_only_their_own_record() -> Result<(), FetchError<()>> {
        use std::sync::Arc;
        let query = Member::select(page())?
            .preload(Member::card()?, Card::select(page())?)
            .preload(Member::readings()?, Reading::select(page())?)
            .with_inverse();
        let mut replies = [
            vec![vec![v(2)], vec![v(1)]],
            vec![vec![v(1), v(10)]],
            vec![vec![v(1), v(7)], vec![v(2), v(8)]],
        ]
        .into_iter();
        let rows = query.run(Dialect::Postgres, |_, _, _| replies.next().ok_or(()))?;
        assert!(rows[0].related.0.is_none());
        let card = rows[1].related.0.as_ref().unwrap();
        assert!(Arc::ptr_eq(&card.parent, &rows[1].record));
        for row in &rows {
            let reading = &row.related.1[0];
            assert_eq!(reading.record.reader_id, row.record.id);
            assert!(Arc::ptr_eq(&reading.parent, &row.record));
        }
        Ok(())
    }

    #[test]
    fn siblings_share_one_parent_page_without_merging_filters() -> Result<(), FetchError<()>> {
        let mut cards = Card::select(one())?;
        cards.gt(&Card::number()?, &id(8))?;
        let mut readings = Reading::select(one())?;
        readings.lt(&Reading::title_id()?, &id(9))?;
        let query = Member::select(page())?
            .preload(Member::card()?, cards)
            .preload_per_parent(
                Member::readings()?,
                readings,
                Reading::title_id()?,
                Order::Desc,
            )?;
        let mut calls = 0;
        type Reader = WithRelations<Member, (Option<Card>, Vec<Reading>)>;
        let rows: Vec<Reader> = query.run(Dialect::Postgres, |sql, params, cap| {
            calls += 1;
            match calls {
                1 => Ok::<_, ()>(vec![vec![v(2)], vec![v(1)], vec![v(3)]]),
                2 => {
                    assert!(sql.contains(r#""number" > $1"#));
                    assert_eq!(params, [b"8".as_slice(), b"{2,1,3}", b"4"]);
                    Ok(vec![vec![v(1), v(10)]])
                }
                3 => {
                    assert_eq!(cap, 3);
                    assert!(sql.contains(r#""title_id" < $1"#));
                    assert_eq!(params, [b"9".as_slice(), b"{2,1,3}", b"1"]);
                    Ok(vec![vec![v(2), v(7)]])
                }
                _ => panic!("unexpected read"),
            }
        })?;
        assert_eq!(calls, 3);
        assert_eq!(rows[0].record.id, id(2));
        assert!(rows[0].related.0.is_none());
        assert_eq!(rows[0].related.1[0].title_id, id(7));
        assert_eq!(rows[1].related.0.as_ref().unwrap().number, id(10));
        assert!(rows[1].related.1.is_empty());
        assert!(rows[2].related.0.is_none() && rows[2].related.1.is_empty());
        Ok(())
    }

    #[test]
    fn nested_siblings_preserve_shared_parents_and_independent_empty_branches(
    ) -> Result<(), FetchError<()>> {
        let members = Member::select(page())?
            .preload(Member::card()?, Card::select(one())?)
            .preload(Member::books()?, Book::select(page())?)
            .preload(Member::readings()?, Reading::select(page())?);
        let query = Book::select(page())?.preload(Book::reader()?, members);
        let mut calls = 0;
        let rows = query.run(Dialect::Postgres, |_, _, _| {
            calls += 1;
            match calls {
                1 => Ok::<_, ()>(vec![vec![v(3)], vec![v(3)], vec![None]]),
                2 => Ok(vec![vec![v(3)]]),
                3 => Ok(vec![]),
                4 => Ok(vec![vec![v(3)], vec![v(3)]]),
                5 => Ok(vec![vec![v(3), v(1)]]),
                _ => panic!("unexpected read"),
            }
        })?;
        assert_eq!(calls, 5);
        let first = rows[0].parent.as_ref().unwrap();
        let ((card, books), readings) = &first.related;
        assert!(card.is_none());
        assert_eq!(books.len(), 2);
        assert_eq!(readings[0].title_id, id(1));
        assert!(std::sync::Arc::ptr_eq(
            first,
            rows[1].parent.as_ref().unwrap()
        ));
        assert!(rows[2].parent.is_none());
        Ok(())
    }

    #[test]
    fn empty_root_skips_every_sibling() -> Result<(), FetchError<()>> {
        let query = Member::select(page())?
            .preload_per_parent(
                Member::readings()?,
                Reading::select(one())?,
                Reading::title_id()?,
                Order::Desc,
            )?
            .preload(Member::card()?, Card::select(one())?);
        let mut calls = 0;
        let rows = query.run(Dialect::Postgres, |_, _, _| {
            calls += 1;
            Ok::<_, ()>(vec![])
        })?;
        assert!(rows.is_empty());
        assert_eq!(calls, 1);
        Ok(())
    }

    #[test]
    fn nested_failure_preserves_each_branch_and_original_depth() -> Result<(), BuildError> {
        let members = Member::select(one())?
            .preload(Member::card()?, Card::select(one())?)
            .preload(Member::readings()?, Reading::select(page())?);
        let books = Book::select(page())?.preload(Book::reader()?, members);
        let query = Member::select(page())?
            .preload(Member::books()?, books)
            .preload(Member::card()?, Card::select(one())?);
        let mut calls = 0;
        let result = query.run(Dialect::Postgres, |_, _, _| {
            calls += 1;
            match calls {
                1..=3 => Ok::<_, ()>(vec![vec![v(1)]]),
                4 => Ok(vec![]),
                5 => Ok(vec![vec![v(7), v(3)]]),
                _ => panic!("unrelated readings must stop the outer branch"),
            }
        });
        let cause = FetchError::Preload {
            depth: 3,
            error: Box::new(PreloadError::UnexpectedChild { row: 0 }),
        };
        let inner = FetchError::PreloadBranch {
            depth: 3,
            index: 1,
            error: Box::new(cause),
        };
        assert_eq!(
            result.err(),
            Some(FetchError::PreloadBranch {
                depth: 1,
                index: 0,
                error: Box::new(inner)
            })
        );
        assert_eq!(calls, 5);
        Ok(())
    }

    #[test]
    fn failures_identify_the_branch_and_skip_remaining_reads() -> Result<(), BuildError> {
        for index in 0..3 {
            let query = Member::select(page())?
                .preload(Member::card()?, Card::select(one())?)
                .preload(Member::books()?, Book::select(page())?)
                .preload(Member::readings()?, Reading::select(page())?);
            let mut calls = 0;
            let result = query.run(Dialect::Postgres, |_, _, _| {
                calls += 1;
                if calls == 1 {
                    return Ok(vec![vec![v(1)]]);
                }
                if calls == index + 2 {
                    return Err("offline");
                }
                Ok(vec![])
            });
            assert_eq!(calls, index + 2);
            assert_eq!(
                result.err(),
                Some(FetchError::PreloadBranch {
                    depth: 1,
                    index,
                    error: Box::new(FetchError::Preload {
                        depth: 1,
                        error: Box::new(PreloadError::Fetch(FetchError::Adapter("offline")))
                    })
                })
            );
        }
        Ok(())
    }
}

model! { struct Edition("editions") { id: Uuid } }
model! { struct CopyRecord("copies") { id: Uuid, edition: Option<Uuid> => "edition_id" } }
model! { struct Cover("covers") { edition: Uuid => "edition_id" } }

associations! {
    has_many Edition::copies(id: Uuid) => CopyRecord::owner(edition?);
    has_one Edition::cover(id: Uuid) => Cover::owner(edition);
}

#[test]
fn uuid_owners_scope_writes_and_check_nullable_links() -> Result<(), BuildError> {
    let a = Uuid::from_bytes([0; 16]);
    let mut last = [0; 16];
    last[15] = 1;
    let b = Uuid::from_bytes(last);
    let row = CopyRecord {
        id: b,
        edition: Some(a),
    };
    let links = CopyRecord::owner()?
        .preload_many(
            &[
                row,
                CopyRecord {
                    id: a,
                    edition: None,
                },
            ],
            Edition::select(one())?,
            |_, params, _| {
                assert_eq!(params[0], a.to_string().as_bytes());
                Ok::<_, ()>(vec![vec![Some(a.to_string().into_bytes())]])
            },
        )
        .unwrap();
    assert_eq!(links.child_to_parent, [Some(0), None]);
    let owner = Edition { id: a };
    let bad = Edition::cover()?.preload(&owner, Cover::select(one())?, |_, _, _| {
        Ok::<_, ()>(vec![vec![Some(b.to_string().into_bytes())]])
    });
    assert!(matches!(bad, Err(PreloadError::UnexpectedChild { row: 0 })));
    let change = Edition::copies()?.insert(&owner)?;
    assert!(matches!(
        change.set(CopyRecord::edition()?, &b),
        Err(BuildError::ProtectedColumn)
    ));
    let update = Edition::copies()?.update_by_key(a, CopyRecord::id()?, &b)?;
    assert!(matches!(
        update.set_null(CopyRecord::edition()?),
        Err(BuildError::ProtectedColumn)
    ));
    let insert = Edition::cover()?.insert_by_key(a)?.statement()?;
    assert_eq!(insert.bindings(), &[Some(a.to_string().into_bytes())]);
    Ok(())
}

#[test]
fn uuid_preload_preserves_nulls_and_shares_distinct_owners() -> Result<(), super::FetchError<()>> {
    use super::{Dialect, ReadQuery};
    let a = Uuid::from_bytes([0; 16]);
    let b = Uuid::from_bytes([255; 16]);
    let value = |key: Uuid| Some(key.to_string().into_bytes());
    let page = PageLimit::new(4).unwrap();
    let query = CopyRecord::select(page)?.preload(CopyRecord::owner()?, Edition::select(page)?);
    let mut calls = 0;
    let rows = query.run(Dialect::Postgres, |sql, params, _| {
        calls += 1;
        match calls {
            1 => Ok::<_, ()>(vec![
                vec![value(a), value(a)],
                vec![value(b), None],
                vec![value(Uuid::from_bytes([1; 16])), value(b)],
                vec![value(Uuid::from_bytes([2; 16])), value(a)],
            ]),
            2 => {
                assert!(sql.contains("ANY($1::uuid[])"));
                assert_eq!(params[0], format!("{{{a},{b}}}").as_bytes());
                Ok(vec![vec![value(b)], vec![value(a)]])
            }
            _ => panic!("unexpected query"),
        }
    })?;
    assert_eq!(calls, 2);
    assert_eq!(rows[0].parent.as_ref().unwrap().id, a);
    assert!(rows[1].parent.is_none());
    assert_eq!(rows[2].parent.as_ref().unwrap().id, b);
    assert!(std::sync::Arc::ptr_eq(
        rows[0].parent.as_ref().unwrap(),
        rows[3].parent.as_ref().unwrap()
    ));
    Ok(())
}

#[test]
fn uuid_joins_compare_full_keys_and_handle_a_missing_owner() -> Result<(), BuildError> {
    use super::{Dialect, FetchError, ReadQuery};
    let key = Some(b"00112233-4455-6677-8899-aabbccddeeff".to_vec());
    let query = || CopyRecord::select(one())?.left_join(CopyRecord::owner()?);
    for other in [
        b"00112233-4455-6677-8899-aabbccddeef0".as_slice(),
        b"7",
        b"bad",
    ] {
        let result = query()?.run(Dialect::Postgres, |_, _, _| {
            Ok::<_, ()>(vec![vec![key.clone(), key.clone(), Some(other.to_vec())]])
        });
        assert!(matches!(result, Err(FetchError::Decode { row: 0, .. })));
    }
    let rows = query()?
        .run(Dialect::Postgres, |_, _, _| {
            Ok::<_, ()>(vec![vec![key.clone(), None, None]])
        })
        .unwrap();
    assert!(rows[0].1.is_none());
    Ok(())
}

model! { struct Favorite("favorites") { member: Id, edition: Uuid } }
model! { struct Related("related") { original: Uuid, sequel: Uuid } }
associations! {
    has_many Member::favorites(id) => Favorite::reader(member);
    has_many Edition::favorites(id: Uuid) => Favorite::title(edition);
    has_many Edition::following(id: Uuid) => Related::source(original);
    has_many Edition::preceding(id: Uuid) => Related::target(sequel);
}

#[test]
fn mixed_links_protect_both_keys_in_both_directions() -> Result<(), BuildError> {
    let owner = id(9);
    let key = Uuid::from_bytes([42; 16]);
    let links = Member::favorites()?.through(Favorite::title()?);
    let readers = Edition::favorites()?.through(Favorite::reader()?);
    assert_eq!(
        links.attach_by_keys(owner, key)?.statement()?.bindings(),
        &[Some(b"9".to_vec()), Some(key.to_string().into_bytes())]
    );
    assert_eq!(
        readers.detach_by_keys(key, owner)?.statement()?.bindings(),
        &[Some(key.to_string().into_bytes()), Some(b"9".to_vec())]
    );
    assert!(matches!(
        links
            .update_link_by_keys(owner, key)?
            .set(Favorite::edition()?, &key),
        Err(BuildError::ProtectedColumn)
    ));
    assert!(matches!(
        readers
            .update_link_by_keys(key, owner)?
            .set(Favorite::member()?, &owner),
        Err(BuildError::ProtectedColumn)
    ));
    Ok(())
}

#[test]
fn uuid_links_deduplicate_targets_and_require_every_match() -> Result<(), BuildError> {
    let a = Uuid::from_bytes([0; 16]);
    let b = Uuid::from_bytes([1; 16]);
    let c = Uuid::from_bytes([2; 16]);
    let editions = [Edition { id: a }, Edition { id: b }];
    let rel = Edition::following()?.through(Related::target()?);
    let page = PageLimit::new(3).unwrap();
    let value = |key: Uuid| Some(key.to_string().into_bytes());
    let load = |found: bool| {
        rel.preload_many(
            &editions,
            Related::select(page).unwrap(),
            Edition::select(page).unwrap(),
            |sql, params, _| {
                if sql.contains("related") {
                    assert_eq!(params[0], a.to_string().as_bytes());
                    assert_eq!(params[1], b.to_string().as_bytes());
                    Ok::<_, ()>(vec![
                        vec![value(b), value(c)],
                        vec![value(a), value(c)],
                        vec![value(a), value(c)],
                    ])
                } else {
                    assert_eq!(params.len(), 2);
                    assert_eq!(params[0], c.to_string().as_bytes());
                    Ok(if found { vec![vec![value(c)]] } else { vec![] })
                }
            },
        )
    };
    let links = load(true).unwrap();
    let first = links.get(a).unwrap();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].id, c);
    assert_eq!(links.targets().len(), 1);
    let second = links.get(b).unwrap();
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].id, first[0].id);
    assert!(matches!(
        load(false),
        Err(PreloadError::MissingParent { .. })
    ));
    Ok(())
}

#[test]
fn through_filters_scope_links_targets_and_uuid_children() -> Result<(), BuildError> {
    let favorites = || Ok::<_, BuildError>(Member::favorites()?.through(Favorite::title()?));
    let mut members = Member::select(one())?;
    let covered = Edition::cover()?.exists()?;
    let available = Edition::copies()?.exists_where(CopyRecord::edition()?.is_not_null())?;
    members.filter(favorites()?.exists_where(covered.and(available)?)?)?;
    assert_eq!(
        members.sql(),
        concat!(
            r#"SELECT "id" FROM "public"."members" WHERE EXISTS (SELECT 1 FROM "public"."favorites" AS "pack.1" "#,
            r#"WHERE "pack.1"."member" = "members"."id" AND EXISTS (SELECT 1 FROM "public"."editions" AS "pack.2" "#,
            r#"WHERE "pack.2"."id" = "pack.1"."edition" AND (EXISTS (SELECT 1 FROM "public"."covers" AS "pack.3" "#,
            r#"WHERE "pack.3"."edition_id" = "pack.2"."id") AND EXISTS (SELECT 1 FROM "public"."copies" AS "pack.3" "#,
            r#"WHERE "pack.3"."edition_id" = "pack.2"."id" AND "pack.3"."edition_id" IS NOT NULL)))) LIMIT $1"#
        )
    );
    let mut empty = Member::select(one())?;
    empty.filter(favorites()?.missing()?)?;
    assert!(empty.sql().contains("WHERE NOT (EXISTS"));
    Ok(())
}

#[test]
fn projected_uuid_join_checks_the_hidden_nullable_owner() -> Result<(), BuildError> {
    use super::{Dialect, FetchError, FieldCode, ReadQuery, RowError};
    let copies = || {
        CopyRecord::select(one())?
            .left_join(CopyRecord::owner()?)?
            .select(CopyRecord::id()?, Edition::id()?)
    };
    let id = Uuid::from_bytes([1; 16]);
    let owner = Uuid::from_bytes([2; 16]);
    let key = |id: Uuid| Some(id.to_string().into_bytes());
    let matched = copies()?
        .run(Dialect::Postgres, |sql, _, _| {
            assert!(sql.starts_with(r#"SELECT l."id", l."edition_id", r."id" FROM "#));
            Ok::<_, ()>(vec![vec![key(id), key(owner), key(owner)]])
        })
        .unwrap();
    assert_eq!(matched, [(id, Some(owner))]);
    let missing = copies()?
        .run(Dialect::Postgres, |_, _, _| {
            Ok::<_, ()>(vec![vec![key(id), None, None]])
        })
        .unwrap();
    assert_eq!(missing, [(id, None)]);
    for (fk, rhs, column) in [(key(owner), key(id), 2), (Some(vec![]), None, 1)] {
        assert_eq!(
            copies()?.run(Dialect::Postgres, |_, _, _| Ok::<_, ()>(vec![vec![
                key(id),
                fk.clone(),
                rhs.clone()
            ]])),
            Err(FetchError::Decode {
                row: 0,
                error: RowError::Invalid {
                    column,
                    code: FieldCode::InvalidValue
                }
            })
        );
    }
    Ok(())
}

mod composite {
    use super::*;
    use crate::{Dialect, FetchError, ReadQuery};

    model! { struct Team("teams") { org: Id, code: Uuid, rank: Id } }
    model! { struct Task("tasks") { tenant: Id, owner: Uuid => "team_code", number: Id } }
    associations! { has_many Team::tasks(org, code: Uuid) => Task::team(tenant, owner); }

    fn raw(n: i64) -> Option<Vec<u8>> {
        Some(n.to_string().into_bytes())
    }
    fn uuid(n: u8) -> Option<Vec<u8>> {
        Some(Uuid::from_bytes([n; 16]).to_string().into_bytes())
    }

    #[test]
    fn joined_pages_resume_only_the_exact_hidden_pair() -> Result<(), BuildError> {
        use crate::Order;
        let code = Uuid::from_bytes([7; 16]);
        let build = || {
            let mut root = Team::select(PageLimit::new(3).unwrap())?;
            root.order_by(&Team::code()?, Order::Desc)?;
            let mut query = root.join_per_parent(
                Team::tasks()?,
                Task::select(one())?,
                Task::number()?,
                Order::Asc,
            )?;
            query.after((id(1), code), id(8))?;
            query.select(Team::rank()?, Task::number()?)
        };
        let groups = build()?
            .run(Dialect::Postgres, |sql, params, cap| {
                assert_eq!(cap, 3);
                assert!(
                    sql.contains(r#"ORDER BY "code" DESC, "org" ASC LIMIT $1"#),
                    "{sql}"
                );
                assert!(
                    sql.contains(r#"WHERE r."tenant" = l."org" AND r."team_code" = l."code""#),
                    "{sql}"
                );
                assert_eq!(
                    params,
                    [
                        b"3".as_slice(),
                        b"1",
                        code.to_string().as_bytes(),
                        b"8",
                        b"1"
                    ]
                );
                Ok::<_, ()>(vec![
                    vec![raw(5), raw(1), uuid(7), raw(9), raw(1), uuid(7)],
                    vec![raw(5), raw(1), uuid(6), raw(2), raw(1), uuid(6)],
                    vec![raw(5), raw(2), uuid(6), None, None, None],
                ])
            })
            .unwrap();
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0].children, [id(9)]);
        assert_eq!(groups[1].children, [id(2)]);
        assert!(groups[2].children.is_empty());
        let stale = vec![raw(5), raw(1), uuid(7), raw(8), raw(1), uuid(7)];
        assert!(matches!(
            build()?.run(Dialect::Postgres, |_, _, _| Ok::<_, ()>(
                vec![stale.clone()]
            )),
            Err(FetchError::InvalidCursor { row: 0 })
        ));
        Ok(())
    }

    #[test]
    fn joined_pages_reserve_both_owner_bindings_before_mutation() -> Result<(), BuildError> {
        use crate::Order;
        assert!(matches!(
            Team::select(one())?.join_per_parent(
                Team::tasks()?,
                Task::select(one())?,
                Task::owner()?,
                Order::Asc
            ),
            Err(BuildError::PreloadOrder)
        ));
        let mut query = Team::select(PageLimit::new(5).unwrap())?.join_per_parent(
            Team::tasks()?,
            Task::select(one())?,
            Task::number()?,
            Order::Asc,
        )?;
        let owner = |n| (id(1), Uuid::from_bytes([n; 16]));
        for n in 1..=4 {
            query.after(owner(n), id(8))?;
        }
        assert!(matches!(
            query.after(owner(1), id(9)),
            Err(BuildError::DuplicateCursor)
        ));
        assert!(matches!(
            query.after(owner(5), id(9)),
            Err(BuildError::TooManyBindings)
        ));
        query
            .run(Dialect::Postgres, |_, params, _| {
                assert_eq!(params.len(), 14);
                Ok::<_, ()>(vec![])
            })
            .unwrap();
        Ok(())
    }

    #[test]
    fn projected_pairs_validate_every_hidden_key_and_outer_absence() -> Result<(), BuildError> {
        let query = || {
            Team::select(one())?
                .left_join(Team::tasks()?)?
                .select(Team::rank()?, Task::number()?)
        };
        for row in [
            vec![raw(9), raw(2), uuid(7), raw(8), raw(2), uuid(6)],
            vec![raw(9), raw(2), uuid(7), raw(8), raw(3), uuid(7)],
            vec![raw(9), raw(2), uuid(7), raw(8), raw(2), None],
            vec![raw(9), raw(2), None, None, None, None],
        ] {
            assert!(matches!(
                query()?.run(Dialect::Postgres, |_, _, _| Ok::<_, ()>(vec![row.clone()])),
                Err(FetchError::Decode { row: 0, .. })
            ));
        }
        let next = Team::select(one())?
            .left_join(Team::tasks()?)?
            .left_join(Task::team()?)?
            .select((Team::rank()?, Task::number()?), Team::rank()?)?;
        let rows = next
            .run(Dialect::Postgres, |sql, _, _| {
                assert!(sql.contains(r#"ON r."tenant" = j2."org" AND r."team_code" = j2."code""#));
                Ok::<_, ()>(vec![vec![
                    raw(9),
                    raw(2),
                    uuid(7),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                ]])
            })
            .unwrap();
        assert_eq!(rows, [((id(9), None), None)]);
        Ok(())
    }

    fn team(org: i64, code: u8) -> Team {
        Team {
            org: id(org),
            code: Uuid::from_bytes([code; 16]),
            rank: id(9),
        }
    }
    fn task(tenant: i64, code: u8) -> Task {
        Task {
            tenant: id(tenant),
            owner: Uuid::from_bytes([code; 16]),
            number: id(8),
        }
    }

    #[test]
    fn batches_bind_pairs_in_order_and_reject_unrequested_combinations() -> Result<(), BuildError> {
        let tasks = Team::tasks()?;
        let owners = [team(2, 7), team(1, 6)];
        let mut query = Task::select(one())?;
        query.gt(&Task::number()?, &id(3))?;
        let result=tasks.preload_many(&owners,query,|sql,params,max|{
            assert_eq!(max,1);
            assert!(sql.contains(r#"WHERE "number" > $1 AND ("tenant", "team_code") IN (SELECT * FROM unnest($2::bigint[], $3::uuid[])) LIMIT $4"#),"{sql}");
            let codes=format!("{{{},{}}}",owners[0].code,owners[1].code);
            assert_eq!(params,[b"3".as_slice(),b"{2,1}",codes.as_bytes(),b"1"]);
            Ok::<_,()>(vec![vec![raw(2),uuid(6),raw(8)]])
        });
        assert!(matches!(
            result,
            Err(PreloadError::UnexpectedChild { row: 0 })
        ));
        let owner = Task::team()?;
        let children = [task(1, 6), task(2, 7), task(1, 6)];
        let page = Team::select(PageLimit::new(2).unwrap())?;
        let result = owner.preload_many(&children, page, |_, _, max| {
            assert_eq!(max, 3);
            Ok::<_, ()>(vec![vec![raw(2), uuid(6), raw(9)]])
        });
        assert!(matches!(
            result,
            Err(PreloadError::UnexpectedParent { row: 0 })
        ));
        let page = Team::select(PageLimit::new(2).unwrap())?;
        let result = owner.preload_many(&children, page, |_, _, _| {
            Ok::<_, ()>(vec![vec![raw(1), uuid(6), raw(9)]])
        });
        assert!(matches!(
            result,
            Err(PreloadError::MissingParent { child: 1 })
        ));
        Ok(())
    }

    #[test]
    fn batch_validation_precedes_io() -> Result<(), BuildError> {
        let tasks = Team::tasks()?;
        let page = || Task::select(one());
        assert!(tasks.preload_many(&[], page()?, no_io).unwrap().is_empty());
        assert!(matches!(
            tasks.preload_many(&[team(1, 1), team(1, 1)], page()?, no_io),
            Err(PreloadError::DuplicateRequestedParent { index: 1 })
        ));
        let mut other = page()?;
        other.with_dialect(Dialect::Sqlite);
        assert!(matches!(
            tasks.preload_many(&[team(1, 1)], other, no_io),
            Err(PreloadError::Build(BuildError::UnsupportedDialect))
        ));
        let owners = Task::team()?;
        assert!(matches!(
            owners.preload_many(&[task(1, 1), task(1, 2)], Team::select(one())?, no_io),
            Err(PreloadError::ParentLimitTooSmall {
                required: 2,
                limit: 1
            })
        ));
        let children: Vec<_> = (1..=65).map(|n| task(1, n)).collect();
        assert!(matches!(
            owners.preload_many(&children, Team::select(one())?, no_io),
            Err(PreloadError::TooManyChildren { max: 64 })
        ));
        Ok(())
    }

    #[test]
    fn inverse_shares_rows_and_checks_full_page_duplicates() -> Result<(), BuildError> {
        let owners = Task::team()?;
        let children = [task(1, 6), task(2, 6), task(1, 6)];
        let group = owners
            .preload_many(
                &children,
                Team::select(PageLimit::new(2).unwrap())?,
                |_, _, _| {
                    Ok::<_, ()>(vec![
                        vec![raw(2), uuid(6), raw(9)],
                        vec![raw(1), uuid(6), raw(9)],
                    ])
                },
            )
            .unwrap();
        assert_eq!(group.child_to_parent, [1, 0, 1]);
        let full: Vec<_> = (1..=64).map(|n| task(1, n)).collect();
        let result = owners.preload_many(
            &full,
            Team::select(PageLimit::new(64).unwrap())?,
            |sql, _, max| {
                assert_eq!(max, 64);
                assert!(sql.contains(r#"PARTITION BY "org", "code") DESC, "org", "code""#));
                Ok::<_, ()>(vec![vec![raw(1), uuid(1), raw(9)]; 2])
            },
        );
        assert!(matches!(
            result,
            Err(PreloadError::DuplicateReturnedParent { row: 1 })
        ));
        Ok(())
    }

    #[test]
    fn nested_pair_reads_share_one_parent_and_one_query_per_level() -> Result<(), BuildError> {
        let two = PageLimit::new(2).unwrap();
        let tasks = Task::select(two)?.preload(Task::team()?, Team::select(one())?);
        let query = Team::select(two)?.preload(Team::tasks()?, tasks);
        let mut calls = 0;
        let rows = query
            .run(Dialect::Postgres, |_, _, _| {
                calls += 1;
                Ok::<_, ()>(match calls {
                    1 => vec![vec![raw(1), uuid(7), raw(5)], vec![raw(2), uuid(7), raw(9)]],
                    2 => vec![vec![raw(2), uuid(7), raw(8)], vec![raw(2), uuid(7), raw(6)]],
                    3 => vec![vec![raw(2), uuid(7), raw(9)]],
                    _ => panic!("unexpected read"),
                })
            })
            .unwrap();
        assert_eq!(calls, 3);
        assert!(rows[0].children.is_empty());
        let tasks = &rows[1].children;
        assert_eq!(
            (tasks[0].record.number, tasks[1].record.number),
            (id(8), id(6))
        );
        assert!(std::sync::Arc::ptr_eq(&tasks[0].parent, &tasks[1].parent));
        Ok(())
    }

    #[test]
    fn ranked_pair_reads_check_order_budget_and_group_size() -> Result<(), BuildError> {
        use crate::Order;
        let ranked = |page, key| {
            Team::select(PageLimit::new(2).unwrap())?.preload_per_parent(
                Team::tasks()?,
                Task::select(page)?,
                key,
                Order::Desc,
            )
        };
        assert!(matches!(
            ranked(one(), Task::tenant()?),
            Err(BuildError::PreloadOrder)
        ));
        let rows = || vec![vec![raw(1), uuid(7), raw(5)], vec![raw(1), uuid(8), raw(9)]];
        let result = ranked(PageLimit::new(33).unwrap(), Task::number()?)?
            .run(Dialect::Postgres, |_, _, _| Ok::<_, ()>(rows()));
        assert!(
            matches!(result,Err(FetchError::Preload{error,..}) if *error==PreloadError::TooManyParents{max:1})
        );
        let mut first = true;
        let result = ranked(one(), Task::number()?)?.run(Dialect::Postgres, |_, _, max| {
            assert_eq!(max, 2);
            if first {
                first = false;
                return Ok::<_, ()>(rows());
            }
            Ok(vec![
                vec![raw(1), uuid(7), raw(8)],
                vec![raw(1), uuid(7), raw(6)],
            ])
        });
        assert!(
            matches!(result,Err(FetchError::Preload{error,..}) if *error==PreloadError::ChildLimitExceeded{parent:0,limit:1})
        );
        Ok(())
    }
}

mod optional_pairs {
    use super::*;
    use crate::{Dialect, FetchError, ReadQuery};
    model! { struct Shelf("shelves") { org: Id, code: Uuid } }
    model! { struct Book("books") { id: Id, org: Id, shelf: Option<Uuid> } }
    model! { struct Label("labels") { id: Id, org: Option<Id>, shelf: Option<Uuid> } }
    associations! {
        has_many Shelf::books(org, code: Uuid) => Book::location(org, shelf?);
        has_many Shelf::labels(org, code: Uuid) => Label::location(org?, shelf?);
    }

    #[test]
    fn optional_owner_keeps_positions_and_skips_absent_pairs() -> Result<(), BuildError> {
        let empty = Book {
            id: id(1),
            org: id(4),
            shelf: None,
        };
        let code = Uuid::from_bytes([7; 16]);
        let linked = Book {
            id: id(2),
            org: id(4),
            shelf: Some(code),
        };
        let owner = Book::location()?;
        assert!(owner.select(&empty)?.is_none());
        assert!(owner.select(&linked)?.is_some());
        let missing = owner
            .preload_many(std::slice::from_ref(&empty), Shelf::select(one())?, no_io)
            .unwrap();
        assert_eq!(missing.child_to_parent, [None]);
        let links = owner
            .preload_many(&[empty, linked], Shelf::select(one())?, |_, args, _| {
                assert_eq!(args[0], b"{4}");
                Ok::<_, ()>(vec![vec![
                    Some(b"4".to_vec()),
                    Some(code.to_string().into_bytes()),
                ]])
            })
            .unwrap();
        assert_eq!(links.child_to_parent, [None, Some(0)]);
        Ok(())
    }

    #[test]
    fn full_match_rejects_partial_links_even_in_a_projection() -> Result<(), BuildError> {
        let owner = Label::location()?;
        let empty = Label {
            id: id(1),
            org: None,
            shelf: None,
        };
        assert!(owner.select(&empty)?.is_none());
        for label in [
            Label {
                id: id(1),
                org: Some(id(2)),
                shelf: None,
            },
            Label {
                id: id(1),
                org: None,
                shelf: Some(Uuid::from_bytes([1; 16])),
            },
        ] {
            assert!(matches!(
                owner.preload_many(&[label], Shelf::select(one())?, no_io),
                Err(PreloadError::Build(BuildError::PartialKey))
            ));
        }
        let query = Label::select(one())?
            .left_join(Label::location()?)?
            .select(Label::id()?, Shelf::org()?)?;
        let result = query.run(Dialect::Postgres, |_, _, _| {
            Ok::<_, ()>(vec![vec![
                Some(b"1".to_vec()),
                Some(b"4".to_vec()),
                None,
                None,
                None,
            ]])
        });
        assert!(matches!(result, Err(FetchError::Decode { row: 0, .. })));
        Ok(())
    }
}

mod wide {
    use super::*;

    model! { struct Zone("zones") {
        site: Id, room: Uuid, floor: Id, aisle: Id, rack: Id, shelf: Id, bay: Id, slot: Id
    } }
    model! { struct Bin("bins") {
        site: Id, room: Uuid => "room_ref", floor: Id, aisle: Id, rack: Id, shelf: Id, bay: Id, slot: Id,
        number: Id
    } }
    associations! {
        has_many Zone::bins(site, room: Uuid, floor, aisle, rack, shelf, bay, slot)
            => Bin::zone(site, room, floor, aisle, rack, shelf, bay, slot);
    }

    model! { struct Issue("issues") { org: Id, board: Id, number: Id } }
    model! { struct File("files") {
        id: Id, org: Id, board: Option<Id>, issue: Option<Id>
    } }
    associations! {
        has_many Issue::files(org, board, number) => File::owner(org, board?, issue?);
        has_many Issue::invalid(board, org, number) => File::invalid(board?, org, issue?);
    }

    #[test]
    fn optional_suffix_cannot_hide_a_partial_link() -> Result<(), BuildError> {
        use crate::{Dialect, FetchError, ReadQuery};
        assert!(matches!(Issue::invalid(), Err(BuildError::PartialKey)));
        let owner = File::owner()?;
        let mut file = File {
            id: id(1),
            org: id(2),
            board: None,
            issue: None,
        };
        assert!(owner.select(&file)?.is_none());
        file.issue = Some(id(3));
        assert!(matches!(owner.select(&file), Err(BuildError::PartialKey)));
        // Only the file ID and organization were requested. The hidden
        // board and issue fields must still agree on absence.
        let query = File::select(one())?
            .left_join(owner)?
            .select(File::id()?, Issue::org()?)?;
        let result = query.run(Dialect::Postgres, |_, _, _| {
            Ok::<_, ()>(vec![vec![
                Some(b"1".to_vec()),
                Some(b"2".to_vec()),
                None,
                Some(b"3".to_vec()),
                None,
                None,
                None,
            ]])
        });
        assert!(matches!(
            result,
            Err(FetchError::Decode {
                row: 0,
                error: crate::RowError::Null { column: 2 }
            })
        ));
        Ok(())
    }

    #[test]
    fn all_eight_components_scope_batches_and_writes() -> Result<(), BuildError> {
        let room = Uuid::from_bytes([1; 16]);
        let zone = Zone {
            site: id(1),
            room,
            floor: id(3),
            aisle: id(4),
            rack: id(5),
            shelf: id(6),
            bay: id(7),
            slot: id(8),
        };
        let bins = Zone::bins()?;
        assert!(matches!(
            bins.insert(&zone)?.set(Bin::slot()?, &id(9)),
            Err(BuildError::ProtectedColumn)
        ));
        let key = (
            zone.site, room, zone.floor, zone.aisle, zone.rack, zone.shelf, zone.bay, zone.slot,
        );
        let change = bins.update_by_key(key, Bin::number()?, &id(1))?;
        assert!(matches!(
            change.set(Bin::slot()?, &id(9)),
            Err(BuildError::ProtectedColumn)
        ));
        let mut full = Bin::select(one())?;
        full.where_in(&Bin::number()?, &[id(1); 8])?;
        assert!(matches!(
            bins.preload_many(std::slice::from_ref(&zone), full, no_io),
            Err(PreloadError::Build(BuildError::TooManyBindings))
        ));
        let groups = bins.preload_many(&[zone], Bin::select(one())?, |sql, params, _| {
            assert!(sql.contains(
                r#"WHERE ("site", "room_ref", "floor", "aisle", "rack", "shelf", "bay", "slot""#
            ));
            assert!(sql.contains("$2::uuid[]") && sql.contains("$8::bigint[]"));
            assert_eq!(params[7], b"{8}");
            let row = ["1", &room.to_string(), "3", "4", "5", "6", "7", "9", "1"]
                .iter()
                .map(|n| Some(n.as_bytes().to_vec()))
                .collect();
            Ok::<_, ()>(vec![row])
        });
        assert!(matches!(
            groups,
            Err(PreloadError::UnexpectedChild { row: 0 })
        ));
        Ok(())
    }
}

#[test]
fn optional_preload_checks_uniqueness_before_loading_children() -> Result<(), BuildError> {
    use crate::{Dialect, FetchError, OptionalQuery};
    for count in 0..=2 {
        let query = Member::select(one())?
            .preload(Member::books()?, Book::select(PageLimit::new(5).unwrap())?);
        let mut calls = 0;
        let result = query.run_optional(Dialect::Postgres, |_, params, max| {
            calls += 1;
            if calls == 1 {
                assert_eq!(max, 2);
                assert_eq!(params, [b"2"]);
                Ok::<_, ()>(
                    (1..=count)
                        .map(|n| vec![Some(n.to_string().into_bytes())])
                        .collect(),
                )
            } else {
                assert_eq!(max, 5);
                Ok(vec![vec![Some(b"1".to_vec())]; 2])
            }
        });
        assert_eq!(calls, if count == 1 { 2 } else { 1 });
        match count {
            0 => assert!(result.unwrap().is_none()),
            1 => assert_eq!(result.unwrap().unwrap().children.len(), 2),
            _ => assert!(matches!(
                result,
                Err(FetchError::TooManyRows {
                    limit: 1,
                    actual: 2
                })
            )),
        }
    }
    Ok(())
}

#[test]
fn optional_join_counts_rows_even_when_the_owner_is_the_same() -> Result<(), BuildError> {
    use crate::{Dialect, FetchError, OptionalQuery};
    let query = Member::select(one())?.inner_join(Member::books()?)?;
    let result = query.run_optional(Dialect::Postgres, |_, params, max| {
        assert_eq!(max, 2);
        assert_eq!(params, [b"2"]);
        Ok::<_, ()>(vec![vec![Some(b"1".to_vec()), Some(b"1".to_vec())]; 2])
    });
    assert!(matches!(
        result,
        Err(FetchError::TooManyRows {
            limit: 1,
            actual: 2
        })
    ));
    Ok(())
}

#[test]
fn single_parent_association_preserves_selected_dialect_and_binding_order() -> Result<(), BuildError>
{
    for dialect in [
        super::Dialect::Postgres,
        super::Dialect::Sqlite,
        super::Dialect::Mysql,
    ] {
        let mut query = Book::select(PageLimit::new(8).unwrap())?;
        query.with_dialect(dialect);
        query.filter(Book::owner()?.eq(&id(9)))?;
        Member::books()?.preload(&Member { id: id(3) }, query, |sql, values, cap| {
            assert_eq!(cap, 8);
            assert_eq!(values, [b"9".as_slice(), b"3".as_slice(), b"8".as_slice()]);
            if dialect == super::Dialect::Mysql {
                assert_eq!(sql, "SELECT `holder_id` FROM `public`.`books` WHERE `holder_id` = ? AND `holder_id` IN (?) LIMIT ?");
            } else if dialect == super::Dialect::Sqlite {
                assert!(sql.contains(" IN (?2)"), "{sql}");
            } else {
                assert!(sql.contains(" IN ($2)"), "{sql}");
            }
            Ok::<_, ()>(vec![])
        }).unwrap();
    }
    Ok(())
}

#[test]
fn mysql_unranked_preload_keeps_parent_groups_and_child_bindings() -> Result<(), BuildError> {
    use super::ReadQuery;
    let mut children = Book::select(PageLimit::new(8).unwrap())?;
    children.filter(Book::owner()?.eq(&id(2)))?;
    let query = Member::select(PageLimit::new(8).unwrap())?.preload(Member::books()?, children);
    let mut calls = 0;
    let rows = query.run(super::Dialect::Mysql, |sql, params, cap| {
        calls += 1;
        assert_eq!(cap, 8);
        if calls == 1 {
            assert_eq!(params, [b"8".as_slice()]);
            return Ok::<_, ()>(vec![
                vec![Some(b"1".to_vec())],
                vec![Some(b"2".to_vec())],
                vec![Some(b"3".to_vec())]
            ]);
        }
        assert_eq!(sql, "SELECT `holder_id` FROM `public`.`books` WHERE `holder_id` = ? AND `holder_id` IN (?, ?, ?) LIMIT ?");
        assert_eq!(params, [b"2".as_slice(), b"1".as_slice(), b"2".as_slice(), b"3".as_slice(), b"8".as_slice()]);
        Ok(vec![vec![Some(b"2".to_vec())], vec![Some(b"2".to_vec())]])
    }).unwrap();
    assert_eq!(calls, 2);
    assert_eq!(rows.len(), 3);
    assert!(rows[0].children.is_empty());
    assert_eq!(rows[1].children.len(), 2);
    assert!(rows[2].children.is_empty());
    let mut empty_calls = 0;
    let empty = Member::select(PageLimit::new(8).unwrap())?
        .preload(Member::books()?, Book::select(PageLimit::new(8).unwrap())?)
        .run(super::Dialect::Mysql, |_, _, _| {
            empty_calls += 1;
            Ok::<_, ()>(vec![])
        })
        .unwrap();
    assert!(empty.is_empty());
    assert_eq!(empty_calls, 1);
    Ok(())
}
