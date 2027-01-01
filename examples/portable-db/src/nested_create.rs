use pack_db::{
    associations, cast, model, BuildError, Changeset, Database, Id, Nested, NestedWriteError,
    Order, PageLimit, Text, TransactionError, WriteError, WriteSession,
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
pub fn verify<D: Database>(db: &D) -> Result<(), String>
where
    D::Error: std::fmt::Debug,
{
    let mut parents = Board::select(PageLimit::new(8).unwrap()).map_err(error)?;
    parents
        .order_by(&Board::id().map_err(error)?, Order::Asc)
        .map_err(error)?;
    let parents = db.all(parents).map_err(error)?;
    assert_eq!(parents.len(), 1);
    assert_eq!(parents[0].name, Text::parse(b"board", 20).unwrap());
    let mut children = Entry::select(PageLimit::new(8).unwrap()).map_err(error)?;
    children
        .order_by(&Entry::id().map_err(error)?, Order::Asc)
        .map_err(error)?;
    let children = db.all(children).map_err(error)?;
    assert_eq!(children.len(), 2);
    assert_eq!(
        children
            .iter()
            .map(|row| row.title.clone())
            .collect::<Vec<_>>(),
        vec![
            Text::parse(b"first", 8).unwrap(),
            Text::parse(b"second", 8).unwrap()
        ]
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
    let saved = draft
        .save(
            db,
            |write, name| write.set(Board::name()?, &name),
            |write, title| write.set(Entry::title()?, &title),
        )
        .map_err(error)?;
    assert_eq!(saved.children.len(), 2);
    assert_ne!(saved.children[0].id, saved.children[1].id);
    for row in saved.children {
        assert_eq!(row.board, saved.record.id);
    }
    verify(db)?;
    let invalid = [[("title", "")]];
    assert!(scope()?
        .cast(
            None,
            Ok(Text::parse(b"invalid", 20).unwrap()),
            &invalid,
            child
        )
        .is_err());
    verify(db)?;
    let duplicate = [[("title", "same")], [("title", "same")]];
    let result = scope()?
        .cast(
            None,
            Ok(Text::parse(b"duplicate", 20).unwrap()),
            &duplicate,
            child,
        )
        .map_err(error)?
        .save(
            db,
            |write, name| write.set(Board::name()?, &name),
            |write, title| write.set(Entry::title()?, &title),
        );
    assert!(matches!(
        result,
        Err(TransactionError::Operation(NestedWriteError::Child {
            index: 1,
            ..
        }))
    ));
    verify(db)?;
    let mut index = 0;
    let result = scope()?
        .cast(
            None,
            Ok(Text::parse(b"ownership", 20).unwrap()),
            &rows,
            child,
        )
        .map_err(error)?
        .save(
            db,
            |write, name| write.set(Board::name()?, &name),
            |write, title| {
                index += 1;
                if index == 2 {
                    write.set(Entry::board()?, &Id::new(999).unwrap())
                } else {
                    write.set(Entry::title()?, &title)
                }
            },
        );
    assert!(matches!(
        result,
        Err(TransactionError::Operation(NestedWriteError::Child {
            index: 1,
            error: WriteError::Build(BuildError::ProtectedColumn)
        }))
    ));
    verify(db)
}
