use super::{associations, model, BuildError, Id, PageLimit, PreloadError, RawRows};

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
