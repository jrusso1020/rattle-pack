//! Run with scripts/showcase lending on an empty, disposable PostgreSQL.
use pack_db::postgres::{Constraint, Error};
use pack_db::schema::{BigInt, Change, Column, Kind, Table, Text as SqlText};
use pack_db::{
    associations, model, BuildError, Database, Id, Migration, Order, PageLimit, Postgres,
    PostgresSchema, Session, Text, TransactionError, WriteError, WriteSession,
};

model! {
    pub struct Member("members") {
        pub id: Id,
        pub name: Text(32),
    }
}

model! {
    pub struct Card("cards") {
        pub member: Id => "member_id",
        pub number: Id,
    }
}

model! {
    pub struct Book("books") {
        pub id: Id,
        pub title: Text(64),
        pub holder: Option<Id> => "holder_id",
        pub version: Id,
    }
}

model! {
    pub struct Reading("reading_list") {
        pub member_id: Id,
        pub book_id: Id,
    }
}

associations! {
    pub has_many Member::readings(id) => Reading::member(member_id);
    pub has_many Book::readings(id) => Reading::book(book_id);
    pub has_one Member::card(id) => Card::owner(member);
    pub has_many Member::books(id) => Book::borrower(holder?);
}

fn install(db: &Postgres<'_>) {
    let member = BigInt::new().references("members", "id");
    let members = Table::new("members")
        .add("id", Kind::Identity)
        .add("name", SqlText::new().printable(32));
    let cards = Table::new("cards")
        .column(Column::new("member_id", member).unique())
        .add("number", Kind::Identity);
    let books = Table::new("books")
        .add("id", Kind::Identity)
        .add("title", SqlText::new().printable(64))
        .column(Column::new("holder_id", member).nullable())
        .add("version", BigInt::new().positive().default_value(1));
    let readings = Table::new("reading_list")
        .add("member_id", member)
        .add("book_id", BigInt::new().references("books", "id"))
        .primary_key(&["member_id", "book_id"]);
    let migration = Migration::schema(
        1,
        "library",
        PostgresSchema,
        &[
            Change::CreateTable(members),
            Change::CreateTable(cards),
            Change::CreateTable(books),
            Change::CreateTable(readings),
        ],
    )
    .unwrap();
    db.migrate(&[migration]).unwrap();
}

fn reading_lists(db: &Postgres<'_>, members: &[Member], books: &[Book]) -> Result<(), BuildError> {
    let page = PageLimit::new(10).unwrap();
    let ada = members[0].id;
    let grace = members[1].id;
    for (member, book) in [(ada, books[0].id), (ada, books[1].id), (grace, books[0].id)] {
        let link = Reading::insert()?
            .set(Reading::member_id()?, &member)?
            .set(Reading::book_id()?, &book)?;
        db.insert(link).unwrap().unwrap();
    }
    let mut order = Reading::select(page)?;
    order
        .order_by(&Reading::book_id()?, Order::Asc)?
        .order_by(&Reading::member_id()?, Order::Asc)?;
    let reading_list = Member::readings()?.through(Reading::book()?);
    let lists = db
        .through(&reading_list, members, order, Book::select(page)?)
        .unwrap();
    assert_eq!(lists.targets().len(), 2);
    assert_eq!(lists.get(ada).unwrap()[0].id, books[0].id);
    assert_eq!(lists.get(ada).unwrap()[1].id, books[1].id);
    assert_eq!(lists.get(grace).unwrap()[0].id, books[0].id);

    // Remove a membership without deleting its book or the other member's link.
    let remove =
        Reading::delete(Reading::member_id()?, &ada)?.filter(Reading::book_id()?, &books[0].id)?;
    db.delete(remove).unwrap().unwrap();
    let readers = Book::readings()?.through(Reading::member()?);
    let by_book = db
        .through(
            &readers,
            books,
            Reading::select(page)?,
            Member::select(page)?,
        )
        .unwrap();
    assert_eq!(by_book.get(books[0].id).unwrap().len(), 1);
    assert_eq!(by_book.get(books[0].id).unwrap()[0].id, grace);
    assert_eq!(by_book.get(books[1].id).unwrap()[0].id, ada);
    assert!(by_book.get(books[2].id).unwrap().is_empty());
    println!("Two reading lists shared one book. Removing a link preserved the other reader.");
    Ok(())
}

fn joined_shelf(db: &Postgres<'_>, members: &[Member], books: &[Book]) -> Result<(), BuildError> {
    let page = PageLimit::new(10).unwrap();
    let shelf = |limit| {
        let mut readers = Member::select(limit)?;
        readers.order_by(&Member::id()?, Order::Asc)?;
        let mut loans = readers.left_join(Member::books()?)?;
        loans.order_by(&Book::id()?, Order::Asc)?;
        Ok::<_, BuildError>(loans)
    };
    let loans = db.all(shelf(page)?).unwrap();
    assert_eq!(loans.len(), 3);
    assert_eq!(loans[0].0.id, members[0].id);
    assert_eq!(loans[0].1.as_ref().unwrap().id, books[0].id);
    assert_eq!(loans[1].0.id, members[0].id);
    assert_eq!(loans[1].1.as_ref().unwrap().id, books[2].id);
    assert_eq!(loans[2].0.id, members[1].id);
    assert!(loans[2].1.is_none());

    // A two-row page ends before Grace. An ON condition keeps her in the result.
    let first = db.all(shelf(PageLimit::new(2).unwrap())?).unwrap();
    assert_eq!(first.len(), 2);
    assert_eq!(first[1].0.id, members[0].id);
    let mut moon = shelf(page)?;
    moon.on(Book::title()?.eq(&books[0].title))?;
    let selected = db.all(moon).unwrap();
    assert_eq!(selected.len(), 2);
    assert_eq!(selected[0].1.as_ref().unwrap().id, books[0].id);
    assert_eq!(selected[1].0.id, members[1].id);
    assert!(selected[1].1.is_none());

    let mut copies = Book::select(page)?;
    copies.order_by(&Book::id()?, Order::Asc)?;
    let borrowed = db.all(copies.inner_join(Book::borrower()?)?).unwrap();
    assert_eq!(borrowed.len(), 2);
    assert_eq!(borrowed[0].0.id, books[0].id);
    assert_eq!(borrowed[1].0.id, books[2].id);
    assert!(borrowed
        .iter()
        .all(|(_, reader)| reader.id == members[0].id));
    println!("Two loans for Ada, none for Grace. The inner join skipped the available book.");
    Ok(())
}

fn exercise(db: &Postgres<'_>) -> Result<(), BuildError> {
    let page = PageLimit::new(10).unwrap();
    let one = PageLimit::new(1).unwrap();
    let mut members = Vec::new();
    for name in ["Ada", "Grace"] {
        let insert = Member::insert()?.set(
            Member::name()?,
            &Member::name()?.cast(name.as_bytes()).unwrap(),
        )?;
        members.push(db.insert(insert).unwrap().unwrap());
    }
    let ada = &members[0];
    let grace = &members[1];
    let card = Card::insert()?.set(Card::member()?, &ada.id)?;
    db.insert(card).unwrap().unwrap();
    let cards = db
        .child_per_parent(&Member::card()?, &members, Card::select(one)?)
        .unwrap();
    assert_eq!(cards[0].as_ref().unwrap().member, ada.id);
    assert!(cards[1].is_none());
    assert!(db
        .child(&Member::card()?, grace, Card::select(one)?)
        .unwrap()
        .is_none());

    for (title, borrowed) in [("The Moon", true), ("The Sun", false), ("The Stars", true)] {
        let insert = Book::insert()?.set(
            Book::title()?,
            &Book::title()?.cast(title.as_bytes()).unwrap(),
        )?;
        let insert = if borrowed {
            insert.set(Book::holder()?, &ada.id)?
        } else {
            insert
        };
        db.insert(insert).unwrap().unwrap();
    }
    let mut shelf = Book::select(page)?;
    shelf.order_by(&Book::id()?, Order::Asc)?;
    let books = db.all(shelf).unwrap();
    let links = db
        .parents(&Book::borrower()?, &books, Member::select(one)?)
        .unwrap();
    assert_eq!(links.parents.len(), 1);
    assert_eq!(links.parents[0].id, ada.id);
    assert_eq!(links.child_to_parent, [Some(0), None, Some(0)]);
    let groups = db
        .children_many(&Member::books()?, &members, Book::select(page)?)
        .unwrap();
    assert_eq!(groups[0].rows.len(), 2);
    assert!(groups[1].rows.is_empty());
    println!("One card, two borrowed books and one available book. Two loans share one borrower.");

    joined_shelf(db, &members, &books)?;

    // A foreign key blocks erasing the member. A nonunique scope must roll back.
    assert!(matches!(db.delete(Member::delete(Member::id()?, &ada.id)?),
        Err(TransactionError::Operation(WriteError::Adapter(Error::Constraint(v)))) if v.kind == Constraint::ForeignKey));
    assert!(matches!(
        db.delete(Book::delete(Book::holder()?, &ada.id)?),
        Err(TransactionError::Rollback {
            operation: WriteError::Adapter(Error::TooManyRows),
            ..
        })
    ));
    assert_eq!(db.all(Book::select(page)?).unwrap().len(), 3);

    // A composed deletion participates in the caller's rollback.
    let undo = Card::delete(Card::member()?, &ada.id)?;
    let pending = Member::select(page)?.left_join(Member::card()?)?;
    let rolled_back = db.transaction(|tx| {
        let removed = tx.delete(undo).unwrap().unwrap();
        let readers = tx.all(pending).unwrap();
        assert_eq!(readers.len(), 2);
        assert!(readers.iter().all(|(_, card)| card.is_none()));
        Err::<(), Id>(removed.member)
    });
    assert_eq!(rolled_back, Err(TransactionError::Operation(ada.id)));
    assert!(db
        .child(&Member::card()?, ada, Card::select(one)?)
        .unwrap()
        .is_some());

    reading_lists(db, &members, &books)?;
    // The join's foreign key protects a book while a reading list refers to it.
    assert!(
        matches!(db.delete(Book::delete(Book::id()?, &books[0].id)?),
        Err(TransactionError::Operation(WriteError::Adapter(Error::Constraint(v)))) if v.kind == Constraint::ForeignKey && v.matches("public", "reading_list", "reading_list_book_id_fkey"))
    );

    let old = &books[2];
    let transfer = Book::update(Book::id()?, &old.id)?
        .optimistic_lock(Book::version()?, old.version)?
        .set(Book::holder()?, &grace.id)?;
    let current = db.update(transfer).unwrap().unwrap();
    let remove = |holder: Id, version: Id| {
        Book::delete(Book::id()?, &old.id)?
            .filter(Book::holder()?, &holder)?
            .optimistic_lock(Book::version()?, version)
    };
    assert!(db.delete(remove(grace.id, old.version)?).unwrap().is_none());
    assert!(db
        .delete(remove(ada.id, current.version)?)
        .unwrap()
        .is_none());
    let removed = db
        .delete(remove(grace.id, current.version)?)
        .unwrap()
        .unwrap();
    assert_eq!(removed.id, old.id);
    assert_eq!(removed.title, old.title);
    assert_eq!(removed.version, current.version);
    assert_eq!(removed.holder, Some(grace.id));
    assert!(db
        .delete(remove(grace.id, current.version)?)
        .unwrap()
        .is_none());
    println!(
        "Foreign key, multi-row abort, explicit rollback, stale deletion and RETURNING passed."
    );
    Ok(())
}

fn main() {
    let db = Postgres::new(5432, "pack", "postgres").unwrap();
    install(&db);
    exercise(&db).unwrap();
}
