use pack_db::{
    associations, model, BuildError, Database, Dialect, FetchError, Id, Order, PageLimit,
    PreloadError, RawRows,
};
model! { pub struct Family("portable_families") { pub id: Id } }
model! { pub struct Child("portable_children") { pub id: Id, pub family: Option<Id>, pub scope: Id, pub value: Option<Id> } }
model! { pub struct Event("portable_child_events") { pub id: Id, pub child: Option<Id>, pub scope: Id, pub value: Option<Id> } }
associations! { has_many Family::children(id) => Child::parent(family?); has_many Child::events(id) => Event::owner(child?); }
fn error(e: impl std::fmt::Debug) -> String {
    format!("{e:?}")
}
fn id(n: i64) -> Id {
    Id::new(n).unwrap()
}
pub fn check<D: Database>(db: &D) -> Result<(), String>
where
    D::Error: std::fmt::Debug,
{
    for parent in [1, 2, 3] {
        let mut query = Child::select(PageLimit::new(8).unwrap()).map_err(error)?;
        query
            .filter(Child::scope().map_err(error)?.eq(&id(9)))
            .map_err(error)?;
        query
            .order_by(&Child::id().map_err(error)?, Order::Asc)
            .map_err(error)?;
        let rows = db
            .children(
                &Family::children().map_err(error)?,
                &Family { id: id(parent) },
                query,
            )
            .map_err(error)?;
        let expected = if parent == 2 { vec![2, 4] } else { vec![] };
        assert_eq!(
            rows.iter().map(|r| r.id.get()).collect::<Vec<_>>(),
            expected
        );
        for row in &rows {
            assert_eq!(row.family, Some(id(parent)));
            assert_eq!(row.scope, id(9));
        }
        if parent == 2 {
            assert_eq!(rows[0].value, None);
            assert_eq!(rows[1].value, Some(id(7)));
        }
    }
    let relation = Family::children().map_err(error)?;
    let parents = [
        Family { id: id(3) },
        Family { id: id(2) },
        Family { id: id(1) },
    ];
    let query = || -> Result<_, String> {
        let mut query = Child::select(PageLimit::new(8).unwrap()).map_err(error)?;
        query
            .filter(Child::scope().map_err(error)?.eq(&id(9)))
            .map_err(error)?;
        query
            .order_by(&Child::id().map_err(error)?, Order::Asc)
            .map_err(error)?;
        Ok(query)
    };
    let mut selected_parents = Family::select(PageLimit::new(8).unwrap()).map_err(error)?;
    selected_parents
        .order_by(&Family::id().map_err(error)?, Order::Asc)
        .map_err(error)?;
    let loaded = db
        .all(selected_parents.preload(Family::children().map_err(error)?, query()?))
        .map_err(error)?;
    assert_eq!(
        loaded
            .iter()
            .map(|group| group.record.id.get())
            .collect::<Vec<_>>(),
        vec![1, 2, 3]
    );
    assert_eq!(
        loaded
            .iter()
            .map(|group| group
                .children
                .iter()
                .map(|child| child.id.get())
                .collect::<Vec<_>>())
            .collect::<Vec<_>>(),
        vec![vec![], vec![2, 4], vec![]]
    );
    assert_eq!(loaded[1].children[0].value, None);
    assert_eq!(loaded[1].children[1].value, Some(id(7)));
    for group in loaded {
        for child in group.children {
            assert_eq!(child.family, Some(group.record.id));
            assert_eq!(child.scope, id(9));
        }
    }
    let mut empty_parents = Family::select(PageLimit::new(8).unwrap()).map_err(error)?;
    empty_parents
        .filter(Family::id().map_err(error)?.gt(&id(99)))
        .map_err(error)?;
    assert!(db
        .all(empty_parents.preload(Family::children().map_err(error)?, query()?))
        .map_err(error)?
        .is_empty());
    let groups = db
        .children_many(&relation, &parents, query()?)
        .map_err(error)?;
    assert_eq!(groups.len(), 3);
    assert_eq!(
        groups
            .iter()
            .map(|group| group.parent.get())
            .collect::<Vec<_>>(),
        vec![3, 2, 1]
    );
    assert!(groups[0].rows.is_empty());
    assert!(groups[2].rows.is_empty());
    assert_eq!(
        groups[1]
            .rows
            .iter()
            .map(|row| row.id.get())
            .collect::<Vec<_>>(),
        vec![2, 4]
    );
    assert_eq!(groups[1].rows[0].value, None);
    assert_eq!(groups[1].rows[1].value, Some(id(7)));
    for row in &groups[1].rows {
        assert_eq!(row.family, Some(id(2)));
        assert_eq!(row.scope, id(9));
    }
    for (limit, expected) in [
        (8, vec![vec![9], vec![8], vec![]]),
        (1, vec![vec![], vec![8], vec![]]),
    ] {
        let mut scoped = Child::select(PageLimit::new(limit).unwrap()).map_err(error)?;
        scoped
            .filter(Child::scope().map_err(error)?.eq(&id(8)))
            .map_err(error)?;
        scoped
            .order_by(&Child::id().map_err(error)?, Order::Asc)
            .map_err(error)?;
        let groups = db
            .children_many(&relation, &parents, scoped)
            .map_err(error)?;
        assert_eq!(
            groups
                .iter()
                .map(|group| group.parent.get())
                .collect::<Vec<_>>(),
            vec![3, 2, 1]
        );
        assert_eq!(
            groups
                .iter()
                .map(|group| group
                    .rows
                    .iter()
                    .map(|row| row.id.get())
                    .collect::<Vec<_>>())
                .collect::<Vec<_>>(),
            expected
        );
        let mut selected = Family::select(PageLimit::new(8).unwrap()).map_err(error)?;
        selected
            .order_by(&Family::id().map_err(error)?, Order::Desc)
            .map_err(error)?;
        let mut children = Child::select(PageLimit::new(limit).unwrap()).map_err(error)?;
        children
            .filter(Child::scope().map_err(error)?.eq(&id(8)))
            .map_err(error)?;
        children
            .order_by(&Child::id().map_err(error)?, Order::Asc)
            .map_err(error)?;
        let loaded = db
            .all(selected.preload(Family::children().map_err(error)?, children))
            .map_err(error)?;
        assert_eq!(
            loaded
                .iter()
                .map(|group| group.record.id.get())
                .collect::<Vec<_>>(),
            vec![3, 2, 1]
        );
        assert_eq!(
            loaded
                .iter()
                .map(|group| group
                    .children
                    .iter()
                    .map(|child| child.id.get())
                    .collect::<Vec<_>>())
                .collect::<Vec<_>>(),
            expected
        );
        for group in loaded {
            for child in group.children {
                assert_eq!(child.family, Some(group.record.id));
                assert_eq!(child.scope, id(8));
            }
        }
        for group in groups {
            for row in group.rows {
                assert_eq!(row.family, Some(group.parent));
                assert_eq!(row.scope, id(8));
            }
        }
    }
    assert!(db
        .children_many(&relation, &[], query()?)
        .map_err(error)?
        .is_empty());
    assert!(matches!(
        db.children_many(
            &relation,
            &[Family { id: id(2) }, Family { id: id(2) }],
            query()?
        ),
        Err(PreloadError::DuplicateRequestedParent { index: 1 })
    ));
    let excessive: Vec<_> = (1..=15).map(|n| Family { id: id(n) }).collect();
    let bounded = || -> Result<_, String> {
        let mut selected = query()?;
        selected.with_dialect(db.dialect());
        Ok(selected)
    };
    assert!(relation
        .preload_many(&[], bounded()?, |_, _, _| -> Result<RawRows, ()> {
            panic!("empty batch performed I/O")
        })
        .unwrap()
        .is_empty());
    assert!(matches!(
        relation.preload_many(
            &[Family { id: id(2) }, Family { id: id(2) }],
            bounded()?,
            |_, _, _| -> Result<RawRows, ()> { panic!("duplicate batch performed I/O") }
        ),
        Err(PreloadError::DuplicateRequestedParent { index: 1 })
    ));
    assert!(matches!(
        relation.preload_many(&excessive, bounded()?, |_, _, _| -> Result<RawRows, ()> {
            panic!("over-budget batch performed I/O")
        }),
        Err(PreloadError::Build(_))
    ));
    assert!(matches!(
        db.children_many(&relation, &excessive, query()?),
        Err(PreloadError::Build(_))
    ));
    let mut parents = Family::select(PageLimit::new(8).unwrap()).map_err(error)?;
    parents
        .order_by(&Family::id().map_err(error)?, Order::Desc)
        .map_err(error)?;
    let mut children = Child::select(PageLimit::new(8).unwrap()).map_err(error)?;
    children
        .filter(Child::scope().map_err(error)?.eq(&id(8)))
        .map_err(error)?;
    children
        .order_by(&Child::id().map_err(error)?, Order::Asc)
        .map_err(error)?;
    let mut events = Event::select(PageLimit::new(8).unwrap()).map_err(error)?;
    events
        .filter(Event::scope().map_err(error)?.eq(&id(7)))
        .map_err(error)?;
    events
        .order_by(&Event::id().map_err(error)?, Order::Asc)
        .map_err(error)?;
    let query = parents.preload(
        Family::children().map_err(error)?,
        children.preload(Child::events().map_err(error)?, events),
    );
    let loaded = db.all(query).map_err(error)?;
    assert_eq!(
        loaded
            .iter()
            .map(|group| group.record.id.get())
            .collect::<Vec<_>>(),
        vec![3, 2, 1]
    );
    assert!(loaded[2].children.is_empty());
    for (group, child_id, event_ids) in [
        (&loaded[0], 9, vec![200, 201]),
        (&loaded[1], 8, vec![100, 101]),
    ] {
        assert_eq!(group.children.len(), 1);
        let child = &group.children[0];
        assert_eq!(child.record.id, id(child_id));
        assert_eq!(child.record.family, Some(group.record.id));
        assert_eq!(child.record.scope, id(8));
        assert_eq!(
            child
                .children
                .iter()
                .map(|event| event.id.get())
                .collect::<Vec<_>>(),
            event_ids
        );
        for event in &child.children {
            assert_eq!(event.child, Some(child.record.id));
            assert_eq!(event.scope, id(7));
        }
    }
    assert_eq!(loaded[0].children[0].children[0].value, None);
    assert_eq!(loaded[1].children[0].children[1].value, None);
    let mut ranked_parents = Child::select(PageLimit::new(8).unwrap()).map_err(error)?;
    ranked_parents
        .where_in(&Child::id().map_err(error)?, &[id(4), id(8), id(9)])
        .map_err(error)?;
    ranked_parents
        .order_by(&Child::id().map_err(error)?, Order::Desc)
        .map_err(error)?;
    let mut ranked_events = Event::select(PageLimit::new(1).unwrap()).map_err(error)?;
    ranked_events
        .filter(Event::scope().map_err(error)?.eq(&id(7)))
        .map_err(error)?;
    ranked_events
        .order_by(&Event::scope().map_err(error)?, Order::Asc)
        .map_err(error)?;
    let ranked = ranked_parents
        .preload_per_parent(
            Child::events().map_err(error)?,
            ranked_events,
            Event::id().map_err(error)?,
            Order::Asc,
        )
        .map_err(error)?;
    let result = db.all(ranked);
    if db.dialect() == Dialect::Mysql {
        assert!(
            matches!(result, Err(FetchError::Preload{error,..}) if matches!(*error,PreloadError::Build(BuildError::UnsupportedDialect)))
        );
    } else {
        let loaded = result.map_err(error)?;
        assert_eq!(
            loaded
                .iter()
                .map(|group| group.record.id.get())
                .collect::<Vec<_>>(),
            vec![9, 8, 4]
        );
        assert_eq!(
            loaded
                .iter()
                .map(|group| group
                    .children
                    .iter()
                    .map(|event| event.id.get())
                    .collect::<Vec<_>>())
                .collect::<Vec<_>>(),
            vec![vec![200], vec![100], vec![]]
        );
        assert_eq!(loaded[0].children[0].value, None);
        assert_eq!(loaded[1].children[0].value, Some(id(4)));
        for group in loaded {
            for event in group.children {
                assert_eq!(event.child, Some(group.record.id));
                assert_eq!(event.scope, id(7));
            }
        }
    }
    Ok(())
}
