use pack_db::{
    associations, cast, model, BuildError, Changeset, Database, Dialect, Id, Nested, NestedWrite,
    NestedWriteError, Order, PageLimit, SavepointError, SavepointSession, Text, TransactionError,
    WithChildren, WriteError, WriteSession,
};
model! { #[derive(Debug,PartialEq,Eq)] pub struct Board("portable_nested_boards") { #[generated] pub id: Id, pub name: Text(20) } }
model! { #[derive(Debug,PartialEq,Eq)] pub struct Entry("portable_nested_entries") { #[generated] pub id: Id, pub board: Id, pub title: Text(8) } }
associations! { has_many Board::entries(id) => Entry::owner(board); }
fn error(e: impl std::fmt::Debug) -> String {
    format!("{e:?}")
}
fn child(fields: &[(&[u8], &[u8])]) -> Changeset<Text> {
    cast!(Entry {title},fields=>title)
}
fn scope() -> Result<Nested<Board, Entry>, String> {
    Board::entries()
        .map_err(error)?
        .nested(Entry::id().map_err(error)?, PageLimit::new(4).unwrap())
        .map_err(error)
}
fn verify_state<D: Database>(db: &D, updated: bool) -> Result<(), String>
where
    D::Error: std::fmt::Debug,
{
    let mut parents = Board::select(PageLimit::new(8).unwrap()).map_err(error)?;
    parents
        .order_by(&Board::id().map_err(error)?, Order::Asc)
        .map_err(error)?;
    let parents = db.all(parents).map_err(error)?;
    assert_eq!(parents.len(), 1);
    assert_eq!(
        parents[0].name,
        Text::parse(if updated { b"updated" } else { b"board" }, 20).unwrap()
    );
    let mut children = Entry::select(PageLimit::new(8).unwrap()).map_err(error)?;
    children
        .order_by(&Entry::id().map_err(error)?, Order::Asc)
        .map_err(error)?;
    let children = db.all(children).map_err(error)?;
    assert_eq!(children.len(), if updated { 3 } else { 2 });
    assert_eq!(
        children
            .iter()
            .map(|row| row.title.clone())
            .collect::<Vec<_>>(),
        if updated {
            vec![
                Text::parse(b"edited", 8).unwrap(),
                Text::parse(b"second", 8).unwrap(),
                Text::parse(b"third", 8).unwrap(),
            ]
        } else {
            vec![
                Text::parse(b"first", 8).unwrap(),
                Text::parse(b"second", 8).unwrap(),
            ]
        }
    );
    for row in children {
        assert_eq!(row.board, parents[0].id);
    }
    Ok(())
}
pub fn check<D: Database>(db: &D) -> Result<(), String>
where
    D::Tx: WriteSession,
    D::Error: std::fmt::Debug,
{
    let rows = [[("title", "first")], [("title", "second")]];
    let draft = scope()?
        .cast(None, Ok(Text::parse(b"board", 20).unwrap()), &rows, child)
        .map_err(error)?;
    let saved = draft.save(db, rename, retitle).map_err(error)?;
    assert_eq!(saved.children.len(), 2);
    assert_ne!(saved.children[0].id, saved.children[1].id);
    let owner = saved.record.id;
    for row in saved.children {
        assert_eq!(row.board, saved.record.id);
    }
    verify_state(db, false)?;
    let invalid = [[("title", "")]];
    assert!(scope()?
        .cast(
            None,
            Ok(Text::parse(b"invalid", 20).unwrap()),
            &invalid,
            child
        )
        .is_err());
    verify_state(db, false)?;
    let duplicate = [[("title", "same")], [("title", "same")]];
    let result = scope()?
        .cast(
            None,
            Ok(Text::parse(b"duplicate", 20).unwrap()),
            &duplicate,
            child,
        )
        .map_err(error)?
        .save(db, rename, retitle);
    assert!(matches!(
        result,
        Err(TransactionError::Operation(NestedWriteError::Child {
            index: 1,
            ..
        }))
    ));
    verify_state(db, false)?;
    let mut index = 0;
    let result = scope()?
        .cast(
            None,
            Ok(Text::parse(b"ownership", 20).unwrap()),
            &rows,
            child,
        )
        .map_err(error)?
        .save(db, rename, |write, title| {
            index += 1;
            if index == 2 {
                write.set(Entry::board()?, &Id::new(999).unwrap())
            } else {
                write.set(Entry::title()?, &title)
            }
        });
    assert!(matches!(
        result,
        Err(TransactionError::Operation(NestedWriteError::Child {
            index: 1,
            error: WriteError::Build(BuildError::ProtectedColumn)
        }))
    ));
    verify_state(db, false)?;
    owned_updates(db, owner)?;
    owned_deletes(db, owner)
}

pub fn verify<D: Database>(db: &D) -> Result<(), String>
where
    D::Error: std::fmt::Debug,
{
    verify_state(db, true)
}
fn snapshot<D: Database>(db: &D, owner: Id) -> Result<WithChildren<Board, Entry>, String>
where
    D::Error: std::fmt::Debug,
{
    let mut parents = Board::select(PageLimit::new(8).unwrap()).map_err(error)?;
    parents
        .filter(Board::id().map_err(error)?.eq(&owner))
        .map_err(error)?;
    let mut parents = db.all(parents).map_err(error)?;
    assert_eq!(parents.len(), 1);
    let mut children = Entry::select(PageLimit::new(8).unwrap()).map_err(error)?;
    children
        .filter(Entry::board().map_err(error)?.eq(&owner))
        .map_err(error)?;
    children
        .order_by(&Entry::id().map_err(error)?, Order::Asc)
        .map_err(error)?;
    Ok(WithChildren {
        record: parents.pop().unwrap(),
        children: db.all(children).map_err(error)?,
    })
}
fn owned_updates<D: Database>(db: &D, owner: Id) -> Result<(), String>
where
    D::Tx: WriteSession,
    D::Error: std::fmt::Debug,
{
    let loaded = snapshot(db, owner)?;
    let first = loaded.children[0].id;
    let first_text = first.get().to_string();
    let second = loaded.children[1].id;
    let second_text = second.get().to_string();
    let rows = vec![
        vec![("id", first_text.as_str()), ("title", "edited")],
        vec![("id", second_text.as_str()), ("title", "second")],
        vec![("title", "third")],
    ];
    let result = scope()?
        .cast(
            Some(&loaded),
            Ok(Text::parse(b"updated", 20).unwrap()),
            &rows,
            child,
        )
        .map_err(error)?
        .save(db, rename, retitle)
        .map_err(error)?;
    assert_eq!(result.children.len(), 3);
    assert_eq!(result.children[0].id, first);
    assert_eq!(result.children[1].id, second);
    assert_ne!(result.children[2].id, first);
    assert_ne!(result.children[2].id, second);
    verify(db)?;
    let loaded = snapshot(db, owner)?;
    let duplicate = vec![
        vec![("id", first_text.as_str()), ("title", "changed")],
        vec![("title", "temp")],
        vec![("title", "second")],
    ];
    let result = scope()?
        .cast(
            Some(&loaded),
            Ok(Text::parse(b"duplicate-edit", 20).unwrap()),
            &duplicate,
            child,
        )
        .map_err(error)?
        .save(db, rename, retitle);
    assert!(matches!(
        result,
        Err(TransactionError::Operation(NestedWriteError::Child {
            index: 2,
            ..
        }))
    ));
    verify(db)?;
    let loaded = snapshot(db, owner)?;
    let rows = [[("title", "stale")]];
    let created = scope()?
        .cast(
            Some(&loaded),
            Ok(Text::parse(b"updated", 20).unwrap()),
            &rows,
            child,
        )
        .map_err(error)?
        .save(db, rename, retitle)
        .map_err(error)?;
    let stale_id = created.children[0].id;
    let stale_text = stale_id.get().to_string();
    let stale = snapshot(db, owner)?;
    assert!(db
        .delete(Entry::delete(Entry::id().map_err(error)?, &stale_id).map_err(error)?)
        .map_err(error)?
        .is_some());
    let rows = [[("id", stale_text.as_str()), ("title", "ghost")]];
    let result = scope()?
        .cast(
            Some(&stale),
            Ok(Text::parse(b"stale-edit", 20).unwrap()),
            &rows,
            child,
        )
        .map_err(error)?
        .save(db, rename, retitle);
    assert!(matches!(
        result,
        Err(TransactionError::Operation(
            NestedWriteError::ChildMismatch { index: 0 }
        ))
    ));
    verify(db)?;
    let other = db
        .insert(
            Board::insert()
                .map_err(error)?
                .set(
                    Board::name().map_err(error)?,
                    &Text::parse(b"other", 20).unwrap(),
                )
                .map_err(error)?,
        )
        .map_err(error)?
        .ok_or("missing peer parent")?;
    let loaded = snapshot(db, owner)?;
    let rows = [[("title", "foreign")]];
    let created = scope()?
        .cast(
            Some(&loaded),
            Ok(Text::parse(b"updated", 20).unwrap()),
            &rows,
            child,
        )
        .map_err(error)?
        .save(db, rename, retitle)
        .map_err(error)?;
    let foreign_id = created.children[0].id;
    let foreign_text = foreign_id.get().to_string();
    let stale = snapshot(db, owner)?;
    let moved = db
        .update(
            Entry::update(Entry::id().map_err(error)?, &foreign_id)
                .map_err(error)?
                .set(Entry::board().map_err(error)?, &other.id)
                .map_err(error)?,
        )
        .map_err(error)?
        .ok_or("missing peer row")?;
    assert_eq!(moved.board, other.id);
    let rows = [[("id", foreign_text.as_str()), ("title", "steal")]];
    let result = scope()?
        .cast(
            Some(&stale),
            Ok(Text::parse(b"wrong-parent", 20).unwrap()),
            &rows,
            child,
        )
        .map_err(error)?
        .save(db, rename, retitle);
    assert!(matches!(
        result,
        Err(TransactionError::Operation(
            NestedWriteError::ChildMismatch { index: 0 }
        ))
    ));
    assert_eq!(
        snapshot(db, owner)?.record.name,
        Text::parse(b"updated", 20).unwrap()
    );
    let peer = snapshot(db, other.id)?;
    assert_eq!(peer.record.name, Text::parse(b"other", 20).unwrap());
    assert_eq!(peer.children.len(), 1);
    assert_eq!(peer.children[0].id, foreign_id);
    assert_eq!(peer.children[0].title, Text::parse(b"foreign", 8).unwrap());
    assert!(db
        .delete(Entry::delete(Entry::id().map_err(error)?, &foreign_id).map_err(error)?)
        .map_err(error)?
        .is_some());
    assert!(db
        .delete(Board::delete(Board::id().map_err(error)?, &other.id).map_err(error)?)
        .map_err(error)?
        .is_some());
    verify(db)
}

fn rename(write: NestedWrite<Board>, name: Text) -> Result<NestedWrite<Board>, BuildError> {
    write.set(Board::name()?, &name)
}
fn retitle(write: NestedWrite<Entry>, title: Text) -> Result<NestedWrite<Entry>, BuildError> {
    write.set(Entry::title()?, &title)
}

fn owned_deletes<D: Database>(db: &D, owner: Id) -> Result<(), String>
where
    D::Error: std::fmt::Debug,
    D::Tx: WriteSession,
{
    let loaded = snapshot(db, owner)?;
    let first = loaded.children[0].id;
    assert!(db
        .delete(
            Entry::delete(Entry::id().map_err(error)?, &first)
                .map_err(error)?
                .filter(Entry::board().map_err(error)?, &Id::new(999).unwrap())
                .map_err(error)?
        )
        .map_err(error)?
        .is_none());
    assert!(db
        .delete(
            Entry::delete(Entry::id().map_err(error)?, &Id::new(999).unwrap())
                .map_err(error)?
                .filter(Entry::board().map_err(error)?, &owner)
                .map_err(error)?
        )
        .map_err(error)?
        .is_none());
    let id = first.get().to_string();
    let rows = vec![
        vec![("id", id.as_str()), ("_remove", "delete")],
        vec![("title", "second")],
    ];
    let result = scope()?
        .allow_delete()
        .cast(
            Some(&loaded),
            Ok(Text::parse(b"delete-fail", 20).unwrap()),
            &rows,
            child,
        )
        .map_err(error)?
        .save(db, rename, retitle);
    assert!(matches!(
        result,
        Err(TransactionError::Operation(NestedWriteError::Child {
            index: 1,
            ..
        }))
    ));
    verify(db)?;
    let temp = db
        .insert(
            Entry::insert()
                .map_err(error)?
                .set(Entry::board().map_err(error)?, &owner)
                .map_err(error)?
                .set(
                    Entry::title().map_err(error)?,
                    &Text::parse(b"remove", 8).unwrap(),
                )
                .map_err(error)?,
        )
        .map_err(error)?;
    let loaded = snapshot(db, owner)?;
    let id = temp.unwrap().id.get().to_string();
    let rows = [[("id", id.as_str()), ("_remove", "delete")]];
    scope()?
        .allow_delete()
        .cast(
            Some(&loaded),
            Ok(Text::parse(b"updated", 20).unwrap()),
            &rows,
            child,
        )
        .map_err(error)?
        .save(db, rename, retitle)
        .map_err(error)?;
    verify(db)
}

// Same public SavepointSession API; each callback propagates failures to its mark.
pub fn savepoints<D: Database>(db: &D) -> Result<(), String>
where
    D::Error: std::fmt::Debug,
    D::Tx: SavepointSession + WriteSession,
{
    let owner = db
        .all(Board::select(PageLimit::new(1).unwrap()).map_err(error)?)
        .map_err(error)?[0]
        .id;
    let insert = |title: &[u8]| {
        Entry::insert()
            .unwrap()
            .set(Entry::board().unwrap(), &owner)
            .unwrap()
            .set(Entry::title().unwrap(), &Text::parse(title, 8).unwrap())
            .unwrap()
    };
    let durable = db
        .transaction(|tx| -> Result<Id, String> {
            let recovered = tx.savepoint(|tx| -> Result<(), String> {
                tx.insert(insert(b"sp-temp")).map_err(error)?;
                tx.insert(insert(b"second")).map_err(error)?;
                Ok(())
            });
            assert!(matches!(recovered, Err(SavepointError::Operation(_))));
            let row = tx.insert(insert(b"sp-after")).map_err(error)?.unwrap();
            let outer = tx.savepoint(|tx| -> Result<(), String> {
                tx.insert(insert(b"sp-outer")).map_err(error)?;
                tx.savepoint(|tx| -> Result<(), String> {
                    tx.insert(insert(b"sp-inner")).map_err(error)?;
                    Ok(())
                })
                .map_err(error)?;
                Err("rollback outer".into())
            });
            assert!(matches!(outer, Err(SavepointError::Operation(_))));
            Ok(row.id)
        })
        .map_err(error)?;
    // Database::all opens a fresh connection after the outer COMMIT.
    let mut query = Entry::select(PageLimit::new(2).unwrap()).map_err(error)?;
    query
        .filter(Entry::id().map_err(error)?.eq(&durable))
        .map_err(error)?;
    let rows = db.all(query).map_err(error)?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].board, owner);
    assert_eq!(rows[0].title, Text::parse(b"sp-after", 8).unwrap());
    // Cleanup is a separate transaction only after durable visibility is proved.
    assert!(db
        .delete(Entry::delete(Entry::id().map_err(error)?, &durable).map_err(error)?)
        .map_err(error)?
        .is_some());
    verify(db)?;
    let caught = db.transaction(|tx| -> Result<(), String> {
        let _result = tx.savepoint(|tx| -> Result<(), String> {
            assert!(tx.insert(insert(b"second")).is_err());
            Ok(())
        });
        Ok(())
    });
    if db.dialect() == Dialect::Mysql {
        assert!(caught.is_err());
    }
    verify(db)
}
