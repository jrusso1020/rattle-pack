//! Run with scripts/showcase lending on an empty, disposable PostgreSQL.
use pack_db::migration::MigrationError;
use pack_db::postgres::catalog::ExtensionStatus;
use pack_db::postgres::{Constraint, Error};
use pack_db::schema::{
    BigInt, Change, Column, Index, IndexMethod, Kind, OperatorClass, Table, Text as SqlText,
    Uuid as SqlUuid,
};
use pack_db::{
    associations, model, BuildError, Database, FetchError, HasOne, Id, Isolation, Migration, Order,
    PageLimit, Postgres, PostgresSchema, PreloadError, ReadQuery, ReplaceError, ReturningSession,
    Session, Text, TransactionError, TransactionIsolation, Uuid, WriteError, WriteOutcome,
    WriteSession,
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
        pub active: bool,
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
        pub pinned: bool,
    }
}

model! {
    pub struct Shelf("shelves") {
        pub id: Uuid,
        pub name: Text(32),
    }
}

model! {
    pub struct Placement("placements") {
        pub shelf_id: Uuid,
        pub book_id: Id,
        pub featured: bool,
    }
}

model! {
    pub struct Section("sections") {
        pub id: Id,
        pub name: Text(32),
        pub parent: Option<Id> => "parent_id",
        pub published: bool,
    }
}
associations! {
    pub has_many Section::children(id) => Section::owner(parent?);
    pub has_many Shelf::placements(id: Uuid) => Placement::shelf(shelf_id);
    pub has_many Book::placements(id) => Placement::book(book_id);
    pub has_many Member::readings(id) => Reading::member(member_id);
    pub has_many Book::readings(id) => Reading::book(book_id);
    pub has_one Member::card(id) => Card::owner(member);
    pub has_many Member::books(id) => Book::borrower(holder?);
}

fn migrations() -> Vec<Migration> {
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
    let activation = Migration::schema(
        2,
        "card_activation",
        PostgresSchema,
        &[Change::AddColumn(
            "cards",
            Column::new("active", Kind::Boolean(Some(false))),
        )],
    )
    .unwrap();
    let pins = Migration::schema(
        3,
        "reading_list_pins",
        PostgresSchema,
        &[Change::AddColumn(
            "reading_list",
            Column::new("pinned", Kind::Boolean(Some(false))),
        )],
    )
    .unwrap();
    let shelves = Table::new("shelves")
        .add("id", SqlUuid::new().generated())
        .add("name", SqlText::new().printable(32))
        .primary_key(&["id"]);
    let placements = Table::new("placements")
        .add("shelf_id", SqlUuid::new().references("shelves", "id"))
        .add("book_id", BigInt::new().references("books", "id"))
        .add("featured", Kind::Boolean(Some(false)))
        .primary_key(&["shelf_id", "book_id"]);
    let curation = Migration::schema(
        4,
        "curated_shelves",
        PostgresSchema,
        &[
            Change::CreateTable(shelves),
            Change::CreateTable(placements),
        ],
    )
    .unwrap();
    let sections = Table::new("sections")
        .add("id", Kind::Identity)
        .add("name", SqlText::new().printable(32))
        .column(Column::new("parent_id", BigInt::new().references("sections", "id")).nullable())
        .add("published", Kind::Boolean(None));
    let catalog = Migration::schema(
        5,
        "catalog",
        PostgresSchema,
        &[Change::CreateTable(sections)],
    )
    .unwrap();
    let search = Migration::schema(
        6,
        "title_search",
        PostgresSchema,
        &[
            Change::CreateExtensionAt {
                name: "pg_trgm",
                version: "1.5",
            },
            Change::CreateIndex(
                Index::new("books_by_title", "books")
                    .using(IndexMethod::Gin)
                    .key(OperatorClass::GinTrgm("public").on("title")),
            ),
        ],
    )
    .unwrap();
    let upgrade = Migration::schema(
        7,
        "upgrade_search",
        PostgresSchema,
        &[Change::UpdateExtension {
            name: "pg_trgm",
            to: "1.6",
        }],
    )
    .unwrap();
    vec![
        migration, activation, pins, curation, catalog, search, upgrade,
    ]
}

fn upgrade_search(db: &Postgres<'_>, changes: &[Migration]) {
    let versions = db.extension_versions("pg_trgm").unwrap();
    assert!(versions.iter().any(|v| v.version == "1.5" && v.installed));
    assert!(versions.iter().any(|v| v.version == "1.6" && !v.installed));

    // Step 7 can succeed, but a later failure must also undo that update.
    let mut broken = changes.to_vec();
    broken.push(
        Migration::schema(
            8,
            "missing_update",
            PostgresSchema,
            &[Change::UpdateExtension {
                name: "pg_trgm",
                to: "unavailable",
            }],
        )
        .unwrap(),
    );
    assert!(matches!(
        db.migrate(&broken),
        Err(TransactionError::Operation(MigrationError::Install {
            version: 8,
            source: Error::Rejected
        }))
    ));
    assert_eq!(db.migration_status(changes).unwrap().current(), 6);
    assert!(matches!(db.extension_status("pg_trgm").unwrap(),
        ExtensionStatus::Installed { version, .. } if version == "1.5"));

    assert_eq!(db.migrate(changes).unwrap().current(), 7);
    assert!(db.migrate(changes).unwrap().applied().is_empty());
    println!("Failed batch preserved pg_trgm 1.5. Applied the reviewed upgrade to 1.6 once.");
}

// Each endpoint of the same join has its own key type.
fn curated_shelves(db: &Postgres<'_>, books: &[Book]) -> Result<(), BuildError> {
    let mut shelves = Vec::new();
    for name in ["Staff picks", "Astronomy"] {
        let value = Shelf::name()?.cast(name.as_bytes()).unwrap();
        shelves.push(
            db.insert(Shelf::insert()?.set(Shelf::name()?, &value)?)
                .unwrap()
                .unwrap(),
        );
    }
    let staff = &shelves[0];
    let science = &shelves[1];
    let by_shelf = Shelf::placements()?.through(Placement::book()?);
    let by_book = Book::placements()?.through(Placement::shelf()?);
    let moon = &books[0];
    let sun = &books[1];
    let placed = by_shelf.replace(db, staff, &books[..2]).unwrap();
    assert_eq!(placed.added, [moon.id, sun.id]);
    let feature = by_book
        .update_link(moon, staff)?
        .set(Placement::featured()?, &true)?;
    assert!(db.update(feature).unwrap().unwrap().featured);
    let shared = by_book.replace(db, moon, &shelves).unwrap();
    assert_eq!(shared.added, [science.id]);
    assert_eq!(shared.retained, [staff.id]);
    let duplicate = by_shelf
        .attach(staff, moon)?
        .on_conflict(by_shelf.link_key()?)?;
    assert!(db.insert(duplicate).unwrap().is_none());
    assert!(matches!(
        by_book.replace_by_keys(db, moon.id, &[staff.id, staff.id]),
        Err(TransactionError::Operation(ReplaceError::DuplicateTarget))
    ));

    // Both removals must roll back when a new placement references no shelf.
    let missing = Uuid::from_bytes([0; 16]);
    assert!(matches!(
        by_book.replace_by_keys(db, moon.id, &[missing]),
        Err(TransactionError::Operation(ReplaceError::Write(WriteError::Adapter(Error::Constraint(v)))))
            if v.kind == Constraint::ForeignKey
    ));
    let mut expected = [staff.id, science.id];
    expected.sort_unstable();
    let repeat = by_book
        .replace_by_keys(db, moon.id, &[science.id, staff.id])
        .unwrap();
    assert_eq!(repeat.retained, expected);

    let page = PageLimit::new(8).unwrap();
    let mut order = Placement::select(page)?;
    order.order_by(&Placement::book_id()?, Order::Asc)?;
    let picks = db
        .through(&by_shelf, &shelves, order, Book::select(page)?)
        .unwrap();
    let staff_books = picks.get(staff.id).unwrap();
    assert_eq!(staff_books.len(), 2);
    assert_eq!(staff_books[0].id, moon.id);
    assert_eq!(staff_books[1].id, sun.id);
    let science_books = picks.get(science.id).unwrap();
    assert_eq!(science_books.len(), 1);
    assert_eq!(science_books[0].id, moon.id);
    assert_eq!(picks.targets().len(), 2);
    let locations = db
        .through(
            &by_book,
            books,
            Placement::select(page)?,
            Shelf::select(page)?,
        )
        .unwrap();
    assert_eq!(locations.get(moon.id).unwrap().len(), 2);
    assert_eq!(locations.get(sun.id).unwrap()[0].id, staff.id);
    // The Sun starts on one shelf. Another 64 force a second locked page.
    let mut tx = db.begin().unwrap();
    let page = PageLimit::new(64).unwrap();
    let name = Shelf::name()?.cast(b"Temporary").unwrap();
    let mut new_shelves = Vec::new();
    for _ in 0..page.get() {
        new_shelves.push(Shelf::insert()?.set(Shelf::name()?, &name)?);
    }
    let temporary = tx.insert_all_returning(new_shelves, page).unwrap();
    let mut keys: Vec<_> = temporary.iter().map(|s| s.id).collect();
    keys.push(staff.id);
    let grown = by_book.replace_in(&mut tx, sun.id, &keys).unwrap();
    assert_eq!(grown.added.len(), 64);
    keys.sort_unstable();
    let last = keys.pop().unwrap();
    let smaller = by_book.replace_in(&mut tx, sun.id, &keys).unwrap();
    assert_eq!(smaller.retained, keys);
    assert_eq!(smaller.removed, [last]);
    tx.rollback().unwrap();
    println!("Two shelves shared one book. A failed replacement preserved both UUID links.");
    Ok(())
}

// Which of Ada's loans also appear on Grace's reading list?
fn loan_requests(
    db: &Postgres<'_>,
    members: &[Member],
    books: &[Book],
) -> Result<(), FetchError<Error>> {
    let ada = members[0].id;
    let grace = members[1].id;
    let page = PageLimit::new(10).unwrap();
    let requests = || {
        let mut readers = Member::select(page)?;
        readers.order_by(&Member::id()?, Order::Asc)?;
        let mut loans = Book::select(page)?;
        loans
            .eq(&Book::holder()?, &ada)?
            .order_by(&Book::id()?, Order::Asc)?;
        let mut wanted = Reading::select(page)?;
        wanted.eq(&Reading::member_id()?, &grace)?;
        let books = loans.preload(Book::readings()?, wanted);
        Ok::<_, BuildError>(readers.preload(Member::books()?, books))
    };

    let rows = db.all(requests()?)?;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].record.id, ada);
    assert_eq!(rows[1].record.id, grace);
    assert!(rows[1].children.is_empty());
    let loans = &rows[0].children;
    assert_eq!(loans.len(), 2);
    assert_eq!(loans[0].record.id, books[0].id);
    assert_eq!(loans[0].children.len(), 1);
    assert_eq!(loans[0].children[0].member_id, grace);
    assert_eq!(loans[1].record.id, books[2].id);
    assert!(loans[1].children.is_empty());

    // Read an uncommitted deletion through the same session, then undo it.
    let mut tx = db.begin().unwrap();
    let readers = Book::readings()?.through(Reading::member()?);
    let remove = readers.detach_by_keys(books[0].id, grace)?;
    assert!(tx.delete(remove).unwrap().unwrap().pinned);
    let pending = tx.all(requests()?)?;
    assert!(pending[0].children[0].children.is_empty());
    tx.rollback().unwrap();
    assert_eq!(db.all(requests()?)?[0].children[0].children.len(), 1);
    println!("Grace wants one of Ada's two loans. A rolled-back change restored her request.");
    Ok(())
}

fn reading_lists(db: &Postgres<'_>, members: &[Member], books: &[Book]) -> Result<(), BuildError> {
    let page = PageLimit::new(10).unwrap();
    let ada = members[0].id;
    let grace = members[1].id;
    let reading_list = Member::readings()?.through(Reading::book()?);
    let shared = &books[0];
    for (member, book) in [
        (&members[0], shared),
        (&members[0], &books[1]),
        (&members[1], shared),
    ] {
        let link = db
            .insert(reading_list.attach(member, book)?)
            .unwrap()
            .unwrap();
        assert!(!link.pinned);
    }
    let pin = reading_list
        .update_link(&members[1], shared)?
        .set(Reading::pinned()?, &true)?;
    let pinned = db.update(pin).unwrap().unwrap();
    assert!(pinned.pinned);
    assert_eq!((pinned.member_id, pinned.book_id), (grace, shared.id));

    // A duplicate add keeps the existing pin. A missing link stays missing.
    let retry = reading_list
        .attach_by_keys(grace, shared.id)?
        .on_conflict(reading_list.link_key()?)?;
    assert!(db.insert(retry).unwrap().is_none());
    let absent = reading_list
        .update_link_by_keys(grace, books[1].id)?
        .set(Reading::pinned()?, &true)?;
    assert!(db.update(absent).unwrap().is_none());
    let missing = Id::new(999).unwrap();
    for (member, book) in [(missing, shared.id), (ada, missing)] {
        let invalid = reading_list.attach_by_keys(member, book)?;
        assert!(matches!(db.insert(invalid),
            Err(TransactionError::Operation(WriteError::Adapter(Error::Constraint(v))))
                if v.kind == Constraint::ForeignKey));
    }
    loan_requests(db, members, books).unwrap();
    let mut order = Reading::select(page)?;
    order
        .order_by(&Reading::book_id()?, Order::Asc)?
        .order_by(&Reading::member_id()?, Order::Asc)?;
    let lists = db
        .through(&reading_list, members, order, Book::select(page)?)
        .unwrap();
    assert_eq!(lists.targets().len(), 2);
    assert_eq!(lists.get(ada).unwrap()[0].id, books[0].id);
    assert_eq!(lists.get(ada).unwrap()[1].id, books[1].id);
    assert_eq!(lists.get(grace).unwrap()[0].id, books[0].id);

    // Remove a membership without deleting its book or the other member's link.
    let remove = reading_list.detach(&members[0], shared)?;
    assert!(!db.delete(remove).unwrap().unwrap().pinned);
    let retry = reading_list.detach_by_keys(ada, shared.id)?;
    assert!(db.delete(retry).unwrap().is_none());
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
    println!("Removing Ada's link preserved the shared book and Grace's pin.");
    Ok(())
}

fn replace_lists(db: &Postgres<'_>, members: &[Member], books: &[Book]) -> Result<(), BuildError> {
    let list = Member::readings()?.through(Reading::book()?);
    let grace = &members[1];
    let first = books[0].id;
    let second = books[1].id;
    let third = books[2].id;
    let change = list.replace(db, grace, &books[..2]).unwrap();
    assert_eq!(change.retained, [first]);
    assert_eq!(change.added, [second]);
    let repeat = list
        .replace_by_keys(db, grace.id, &[second, first])
        .unwrap();
    assert_eq!(repeat.retained, [first, second]);
    assert!(repeat.added.is_empty() && repeat.removed.is_empty());

    // The invalid target fails after two removals and one successful addition.
    let missing = Id::new(999).unwrap();
    let failed = list.replace_by_keys(db, grace.id, &[third, missing]);
    assert!(matches!(failed,
        Err(TransactionError::Operation(ReplaceError::Write(WriteError::Adapter(Error::Constraint(v)))))
        if v.kind == Constraint::ForeignKey));
    let restored = list
        .replace_by_keys(db, grace.id, &[first, second])
        .unwrap();
    assert_eq!(restored.retained, [first, second]);
    assert!(restored.removed.is_empty());
    assert!(matches!(
        list.replace_by_keys(db, missing, &[]),
        Err(TransactionError::Operation(ReplaceError::Owner))
    ));

    let ada = members[0].id;
    let rejected = db.transaction_at(Isolation::RepeatableRead, |tx| {
        list.replace_in(tx, ada, &[])
    });
    assert!(matches!(
        rejected,
        Err(TransactionError::Operation(ReplaceError::Isolation))
    ));
    let cleared = list.replace_by_keys(db, ada, &[]).unwrap();
    assert_eq!(cleared.removed, [second]);
    println!("Grace kept her pin across a repeat and a failed replacement. Ada cleared her list.");
    competing_replacements(db, ada, third, second)
}

fn competing_replacements(
    db: &Postgres<'_>,
    ada: Id,
    first: Id,
    next: Id,
) -> Result<(), BuildError> {
    use std::time::{Duration, Instant};
    let list = Member::readings()?.through(Reading::book()?);
    let mut owner = db.begin().unwrap();
    let initial = list.replace_in(&mut owner, ada, &[first]).unwrap();
    assert_eq!(initial.added, [first]);
    assert!(initial.removed.is_empty());

    let waiting = std::thread::spawn(move || {
        let db = Postgres::new(5432, "pack", "postgres").unwrap();
        let list = Member::readings()
            .unwrap()
            .through(Reading::book().unwrap());
        list.replace_by_keys(&db, ada, &[next]).unwrap()
    });
    // Wait for an actual blocked backend, independent of thread scheduling.
    let start = Instant::now();
    loop {
        let rows = owner.query(
            "SELECT EXISTS (SELECT 1 FROM pg_catalog.pg_locks WHERE NOT granted AND pg_backend_pid() = ANY(pg_blocking_pids(pid)))",
            &[], 1
        ).unwrap();
        if rows == [vec![Some(b"t".to_vec())]] {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "replacement never blocked"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    owner.commit().unwrap();
    let change = waiting.join().unwrap();
    assert_eq!(change.removed, [first]);
    assert_eq!(change.added, [next]);
    println!("The second writer waited and replaced the first writer's newly committed link.");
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

fn borrower_cards(db: &Postgres<'_>) -> Result<(), FetchError<Error>> {
    let page = PageLimit::new(10).unwrap();
    let mut shelf = Book::select(page)?;
    shelf.order_by(&Book::id()?, Order::Asc)?;
    let borrowers = Member::select(page)?.preload(Member::card()?, Card::select(page)?);
    let rows = db.all(shelf.preload(Book::borrower()?, borrowers))?;
    assert_eq!(rows.len(), 3);
    let ada = rows[0].parent.as_ref().unwrap();
    assert_eq!(ada.record.name.as_bytes(), b"Ada");
    assert_eq!(ada.child.as_ref().unwrap().member, ada.record.id);
    assert!(rows[1].parent.is_none());
    assert!(std::sync::Arc::ptr_eq(
        ada,
        rows[2].parent.as_ref().unwrap()
    ));

    let mut readers = Member::select(page)?;
    readers.order_by(&Member::id()?, Order::Asc)?;
    let overview = readers
        .preload(Member::card()?, Card::select(page)?)
        .preload_per_parent(
            Member::books()?,
            Book::select(PageLimit::new(2).unwrap())?,
            Book::id()?,
            Order::Desc,
        )?;
    let members = db.all(overview)?;
    assert_eq!(members.len(), 2);
    let (card, loans) = &members[0].related;
    assert_eq!(
        card.as_ref().unwrap().number,
        ada.child.as_ref().unwrap().number
    );
    assert_eq!(loans.len(), 2);
    assert_eq!(loans[0].id, rows[2].record.id);
    let (card, loans) = &members[1].related;
    assert!(card.is_none() && loans.is_empty());
    println!("Two books shared Ada and her card. The available book and Grace's missing card stayed visible.");
    Ok(())
}

// Issuing a card and activating it are separate operations. A retry must
// never replace an existing card or deactivate it.
fn issue_card(db: &Postgres<'_>, ada: &Member, grace: &Member) -> Result<(), BuildError> {
    let issued = db.insert(Member::card()?.insert(ada)?).unwrap().unwrap();
    assert_eq!(issued.member, ada.id);
    assert!(!issued.active);
    let activate = Member::card()?
        .update(ada)?
        .filter(Card::number()?, &issued.number)?
        .set(Card::active()?, &true)?;
    let active = db.update(activate).unwrap().unwrap();
    assert!(active.active);
    assert_eq!(active.number, issued.number);

    let duplicate = Member::card()?.insert_by_key(ada.id)?;
    assert!(matches!(db.insert(duplicate),
        Err(TransactionError::Operation(WriteError::Adapter(Error::Constraint(v))))
            if v.kind == Constraint::Unique && v.matches("public", "cards", "cards_member_id_key")));
    let retry = Member::card()?
        .insert(ada)?
        .on_conflict_do_nothing(Card::member()?)?;
    assert!(db.insert(retry).unwrap().is_none());

    let missing = Id::new(999).unwrap();
    assert!(db
        .insert(Member::card()?.insert_by_key(missing)?)
        .unwrap()
        .is_none());
    let stale = Member {
        id: missing,
        name: Member::name()?.cast(b"Former member").unwrap(),
    };
    assert!(matches!(db.insert(Member::card()?.insert(&stale)?),
        Err(TransactionError::Operation(WriteError::Adapter(Error::Constraint(v))))
            if v.kind == Constraint::ForeignKey && v.matches("public", "cards", "cards_member_id_fkey")));
    let no_card = Member::card()?
        .update_by_key(grace.id)?
        .set(Card::active()?, &true)?;
    assert!(db.update(no_card).unwrap().is_none());

    // Replace a card explicitly in a transaction, then replay stale requests.
    let mut tx = db.begin().unwrap();
    let original = tx
        .delete(Member::card()?.delete_by_key(ada.id)?)
        .unwrap()
        .unwrap();
    assert_eq!(original.number, issued.number);
    assert!(original.active);
    let new = tx
        .insert(Member::card()?.insert_by_key(ada.id)?)
        .unwrap()
        .unwrap();
    assert_ne!(new.number, issued.number);
    assert_eq!(new.member, ada.id);
    let edit = Member::card()?
        .update_by_key(ada.id)?
        .filter(Card::number()?, &issued.number)?
        .set(Card::active()?, &true)?;
    let revoke = Member::card()?
        .delete(ada)?
        .filter(Card::number()?, &issued.number)?;
    assert!(tx.update(edit).unwrap().is_none());
    assert!(tx.delete(revoke).unwrap().is_none());
    let current = tx.all(Card::select(PageLimit::new(2).unwrap())?).unwrap();
    assert_eq!(current.len(), 1);
    assert_eq!(current[0].number, new.number);
    assert_eq!(current[0].member, ada.id);
    assert!(!current[0].active);
    tx.rollback().unwrap();
    println!(
        "Issued and activated one card. Duplicate, missing parent and stale card checks passed."
    );
    Ok(())
}

// The first book is on loan. The second is available and has two requests.
fn reading_sets(db: &Postgres<'_>, first: Id, second: Id) -> Result<(), BuildError> {
    let page = PageLimit::new(8).unwrap();
    let one = PageLimit::new(1).unwrap();
    let book = Book::id()?;
    let requested = Reading::book_id()?;
    let requests = |limit| {
        let mut rows = Reading::select(limit)?;
        rows.order_by(&requested, Order::Desc)?;
        rows.project(requested)
    };
    let loans = || {
        let mut books = Book::select(page)?;
        books.filter(Book::holder()?.is_not_null())?;
        books.project(book)
    };
    let available = || {
        let mut books = Book::select(page)?;
        books.filter(Book::holder()?.is_null())?;
        books.project(book)
    };

    // DISTINCT answers which titles are unavailable. ALL accounts for one
    // physical copy per request, so a second reader still has to wait.
    let unavailable = requests(page)?.except(available()?, page)?;
    assert_eq!(db.all(unavailable).unwrap(), [first]);
    let mut waiting = requests(page)?.except_all(available()?, page)?;
    waiting.order_by(&requested, Order::Asc)?;
    assert_eq!(db.all(waiting).unwrap(), [first, second]);

    let mut titles = loans()?.union(requests(page)?, PageLimit::new(2).unwrap())?;
    titles.order_by(&book, Order::Desc)?;
    assert_eq!(db.all(titles).unwrap(), [second, first]);
    let latest = requests(one)?.intersect(loans()?, page)?;
    assert!(db.all(latest).unwrap().is_empty());

    // The intersection applies to the whole combined page. Retain both
    // requests for the second book, but count the first book only once.
    let activity = loans()?.union_all(requests(page)?, page)?;
    let mut matches = activity.intersect_all(requests(page)?, page)?;
    matches.order_by(&book, Order::Asc)?;
    assert_eq!(db.all(matches).unwrap(), [first, second, second]);
    println!(
        "One unavailable title and two waiting readers. Set pages preserved repeated requests."
    );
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
    issue_card(db, ada, grace)?;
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

    borrower_cards(db).unwrap();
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
    let undo = Member::card()?.delete(ada)?;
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

    curated_shelves(db, &books)?;
    reading_lists(db, &members, &books)?;
    replace_lists(db, &members, &books)?;
    // The join's foreign key protects a book while a reading list refers to it.
    assert!(
        matches!(db.delete(Book::delete(Book::id()?, &books[0].id)?),
        Err(TransactionError::Operation(WriteError::Adapter(Error::Constraint(v)))) if v.kind == Constraint::ForeignKey && v.matches("public", "reading_list", "reading_list_book_id_fkey"))
    );

    let old = &books[2];
    let transfer = Book::update(Book::id()?, &old.id)?
        .optimistic_lock(Book::version()?, old.version)?
        .set(Book::holder()?, &grace.id)?;
    let WriteOutcome::Applied(current) = db.update_checked(transfer).unwrap() else {
        panic!("current borrower transfer failed");
    };
    let remove = |holder: Id, version: Id| {
        Member::books()?
            .delete_by_key(holder, Book::id()?, &old.id)?
            .optimistic_lock(Book::version()?, version)
    };
    assert!(matches!(
        db.delete_checked(remove(grace.id, old.version)?).unwrap(),
        WriteOutcome::Conflict
    ));
    assert!(matches!(
        db.delete_checked(remove(ada.id, current.version)?).unwrap(),
        WriteOutcome::Missing
    ));
    let WriteOutcome::Applied(removed) = db
        .delete_checked(remove(grace.id, current.version)?)
        .unwrap()
    else {
        panic!("current borrower could not remove the book");
    };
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
    reading_sets(db, books[0].id, books[1].id)
}

// Count real SELECTs with a full page of members and loans. Keep the
// larger fixture inside a transaction and roll it back after the check.
fn full_page(db: &Postgres<'_>) -> Result<(), BuildError> {
    let page = PageLimit::new(64).unwrap();
    let mut tx = db.begin().unwrap();
    let guest = Member::name()?.cast(b"Guest").unwrap();
    let title = Book::title()?.cast(b"Library copy").unwrap();
    let mut readers = Vec::new();
    for _ in 0..page.get() {
        readers.push(Member::insert()?.set(Member::name()?, &guest)?);
    }
    let mut copies = Vec::new();
    let mut cards = Vec::new();
    for member in tx.insert_all_returning(readers, page).unwrap() {
        cards.push(Member::card()?.insert(&member)?);
        copies.push(
            Book::insert()?
                .set(Book::title()?, &title)?
                .set(Book::holder()?, &member.id)?,
        );
    }
    assert_eq!(tx.insert_all_returning(cards, page).unwrap().len(), 64);
    let mut entries = Vec::new();
    let reading_list = Member::readings()?.through(Reading::book()?);
    let mut all_books = Vec::new();
    for book in tx.insert_all_returning(copies, page).unwrap() {
        all_books.push(book.id);
        entries.push(reading_list.attach_by_keys(book.holder.unwrap(), book.id)?);
    }
    assert_eq!(tx.insert_all_returning(entries, page).unwrap().len(), 64);

    for ranked in [false, true] {
        let mut members = Member::select(page)?;
        members
            .eq(&Member::name()?, &guest)?
            .order_by(&Member::id()?, Order::Desc)?;
        let query = if ranked {
            let one = PageLimit::new(1).unwrap();
            let loans = Book::select(one)?.preload_per_parent(
                Book::readings()?,
                Reading::select(one)?,
                Reading::member_id()?,
                Order::Asc,
            )?;
            members.preload_per_parent(Member::books()?, loans, Book::id()?, Order::Desc)?
        } else {
            let loans = Book::select(page)?.preload(Book::readings()?, Reading::select(page)?);
            members.preload(Member::books()?, loans)
        };
        let mut selects = 0;
        let result = query
            .run(tx.dialect(), |sql, params, cap| {
                selects += 1;
                tx.select(sql, params, cap)
            })
            .unwrap();
        assert_eq!(selects, 3);
        assert_eq!(result.len(), 64);
        for member in result {
            assert_eq!(member.children.len(), 1);
            let loan = &member.children[0];
            assert_eq!(loan.record.holder, Some(member.record.id));
            assert_eq!(loan.children.len(), 1);
            assert_eq!(loan.children[0].member_id, member.record.id);
            assert_eq!(loan.children[0].book_id, loan.record.id);
        }
    }
    // Load the card and the latest loan for each reader from one member page.
    let mut members = Member::select(page)?;
    members
        .eq(&Member::name()?, &guest)?
        .order_by(&Member::id()?, Order::Desc)?;
    let overview = members
        .preload(Member::card()?, Card::select(page)?)
        .preload_per_parent(
            Member::books()?,
            Book::select(PageLimit::new(1).unwrap())?,
            Book::id()?,
            Order::Desc,
        )?;
    let mut selects = 0;
    let results = overview
        .run(tx.dialect(), |sql, params, cap| {
            selects += 1;
            tx.select(sql, params, cap)
        })
        .unwrap();
    assert_eq!(selects, 3);
    assert_eq!(results.len(), 64);
    for member in results {
        let (card, loans) = member.related;
        assert_eq!(card.unwrap().member, member.record.id);
        assert_eq!(loans.len(), 1);
        assert_eq!(loans[0].holder, Some(member.record.id));
    }
    println!("64 members received their card and latest loan in three SELECTs.");

    // The inverse and optional child lookups both need the full 64-key page.
    let one = PageLimit::new(1).unwrap();
    let mut books = Book::select(page)?;
    books
        .eq(&Book::title()?, &title)?
        .order_by(&Book::id()?, Order::Asc)?;
    let owners = Member::select(one)?.preload(Member::card()?, Card::select(one)?);
    let query = books.preload(Book::borrower()?, owners);
    let mut calls = 0;
    let loans = query
        .run(tx.dialect(), |sql, params, cap| {
            calls += 1;
            tx.select(sql, params, cap)
        })
        .unwrap();
    assert_eq!(calls, 3);
    assert_eq!(loans.len(), 64);
    for loan in &loans {
        let owner = loan.parent.as_ref().unwrap();
        assert_eq!(loan.record.holder, Some(owner.record.id));
        assert_eq!(owner.child.as_ref().unwrap().member, owner.record.id);
    }

    // Deliberately misdeclare the loans as one-to-one. The last member
    // has two copies, and the duplicate is row 65 in ordinary ID order.
    let mut readers = Member::select(page)?;
    readers
        .eq(&Member::name()?, &guest)?
        .order_by(&Member::id()?, Order::Asc)?;
    let last = tx
        .last(Member::select(page)?.page_by(Member::id()?, Order::Asc, None)?)
        .unwrap()
        .unwrap();
    let extra = tx
        .insert(
            Member::books()?
                .insert(&last)?
                .set(Book::title()?, &title)?,
        )
        .unwrap()
        .unwrap();
    all_books.push(extra.id);
    let invalid = HasOne::new(
        |m: &Member| m.id,
        |b: &Book| b.holder,
        Member::id()?,
        Book::holder()?,
    );
    let mut copies = Book::select(one)?;
    copies.order_by(&Book::id()?, Order::Asc)?;
    let rejected = tx.all(readers.preload(invalid, copies));
    assert!(
        matches!(rejected, Err(FetchError::Preload { depth: 1, error })
        if matches!(*error, PreloadError::MultipleChildren { parent: 63 }))
    );
    let duplicates = tx.query(
        "SELECT count(*) FROM books WHERE title = 'Library copy' GROUP BY holder_id HAVING count(*) > 1",
        &[], 1,
    ).unwrap();
    assert_eq!(duplicates, vec![vec![Some(b"2".to_vec())]]);
    println!("64 borrowers and cards loaded in three SELECTs. A duplicate at row 65 was rejected.");
    // One complete set spans two pages. Clearing it must include the last row.
    let expanded = reading_list
        .replace_in(&mut tx, last.id, &all_books)
        .unwrap();
    assert_eq!(expanded.added.len(), 64);
    assert_eq!(expanded.retained.len(), 1);
    let cleared = reading_list.replace_in(&mut tx, last.id, &[]).unwrap();
    all_books.sort_unstable();
    assert_eq!(cleared.removed, all_books);
    tx.rollback().unwrap();
    println!("64 members, loans and reading-list entries. Shared and per-parent limits each used three SELECTs.");
    Ok(())
}

// Find each member's two most revised copies of Atlas. Newer copies win ties.
fn top_loans(db: &Postgres<'_>) -> Result<(), BuildError> {
    let mut tx = db.begin().unwrap();
    let member_page = PageLimit::new(3).unwrap();
    let mut members = Vec::new();
    for name in [b"Reader A", b"Reader B", b"Reader C"] {
        let reader =
            Member::insert()?.set(Member::name()?, &Member::name()?.cast(name).unwrap())?;
        members.push(tx.insert(reader).unwrap().unwrap());
    }
    let atlas = Book::title()?.cast(b"Atlas").unwrap();
    let other = Book::title()?.cast(b"Other").unwrap();
    // Exclude the highest version before ranking. Two copies tie for second.
    for (reader, title, version) in [
        (0, &atlas, 2),
        (0, &atlas, 3),
        (0, &atlas, 2),
        (0, &other, 4),
        (1, &atlas, 1),
        (2, &other, 5),
    ] {
        let copy = Member::books()?
            .insert(&members[reader])?
            .set(Book::title()?, title)?
            .set(Book::version()?, &Id::new(version).unwrap())?;
        tx.insert(copy).unwrap().unwrap();
    }

    let mut readers = Member::select(member_page)?;
    readers.order_by(&Member::id()?, Order::Desc)?;
    let mut copies = Book::select(PageLimit::new(2).unwrap())?;
    copies
        .eq(&Book::title()?, &atlas)?
        .order_by(&Book::version()?, Order::Desc)?;
    let query = readers.preload_per_parent(Member::books()?, copies, Book::id()?, Order::Desc)?;
    let mut selects = 0;
    let rows = query
        .run(tx.dialect(), |sql, params, cap| {
            selects += 1;
            tx.select(sql, params, cap)
        })
        .unwrap();
    assert_eq!(selects, 2);
    assert_eq!(rows.len(), 3);
    assert!(rows[0].children.is_empty());
    assert_eq!(rows[1].children.len(), 1);
    assert_eq!(rows[2].children.len(), 2);
    assert_eq!(rows[2].children[0].version.get(), 3);
    assert_eq!(rows[2].children[1].version.get(), 2);

    // Use the same limits and ordering in a single statement. Only Reader A
    // needs a second page. Its remaining copy ties the last one on page one.
    let joined = || {
        let mut readers = Member::select(member_page)?;
        readers.order_by(&Member::id()?, Order::Desc)?;
        let mut copies = Book::select(PageLimit::new(2).unwrap())?;
        copies.eq(&Book::title()?, &atlas)?;
        readers.join_per_parent(
            Member::books()?,
            copies,
            (Book::version()?, Book::id()?),
            (Order::Desc, Order::Desc),
        )
    };
    let mut statements = 0;
    let first = joined()?
        .run(tx.dialect(), |sql, params, cap| {
            statements += 1;
            tx.select(sql, params, cap)
        })
        .unwrap();
    assert_eq!(statements, 1);
    assert_eq!(first.len(), rows.len());
    for (page, preloaded) in first.iter().zip(&rows) {
        assert_eq!(page.record.id, preloaded.record.id);
        assert_eq!(page.children.len(), preloaded.children.len());
        for (a, b) in page.children.iter().zip(&preloaded.children) {
            assert_eq!(a.id, b.id);
        }
    }
    let last = &first[2].children[1];
    let mut next = joined()?;
    next.after(first[2].record.id, (last.version, last.id))?;
    let rest = tx
        .all(next.select(Member::id()?, (Book::version()?, Book::id()?))?)
        .unwrap();
    assert!(rest[0].children.is_empty());
    let single = &first[1].children[0];
    assert_eq!(rest[1].children, vec![(single.version, single.id)]);
    assert_eq!(rest[2].children.len(), 1);
    assert_eq!(rest[2].children[0].0, last.version);
    assert!(rest[2].children[0].1 < last.id);

    // Independent check on the same uncommitted data, using a correlated LIMIT.
    let reference = tx
        .query(
            "SELECT m.id, b.id FROM (SELECT id FROM members ORDER BY id DESC LIMIT 3) m
         LEFT JOIN LATERAL (SELECT id, version FROM books
           WHERE holder_id = m.id AND title = 'Atlas'
           ORDER BY version DESC, id DESC LIMIT 2) b ON true
         ORDER BY m.id DESC, b.version DESC, b.id DESC",
            &[],
            6,
        )
        .unwrap();
    let mut actual = Vec::new();
    for row in rows {
        let member = Some(row.record.id.get().to_string().into_bytes());
        if row.children.is_empty() {
            actual.push(vec![member, None]);
        } else {
            for copy in row.children {
                actual.push(vec![
                    member.clone(),
                    Some(copy.id.get().to_string().into_bytes()),
                ]);
            }
        }
    }
    assert_eq!(actual, reference);
    tx.rollback().unwrap();
    println!(
        "One joined SELECT matched both preload queries. Only Reader A advanced past the tie."
    );
    Ok(())
}

// The catalog has a public hierarchy and an unpublished branch.
// A visible section beneath an unpublished parent is unreachable from the root.
fn catalog_tree(db: &Postgres<'_>) -> Result<(), BuildError> {
    let mut tx = db.begin().unwrap();
    let mut create = |name: &str, parent: Option<&Section>, published: bool| {
        let insert = match parent {
            Some(owner) => Section::children()?.insert(owner)?,
            None => Section::insert()?.set_null(Section::parent()?)?,
        };
        let insert = insert
            .set(Section::name()?, &Text::parse(name.as_bytes(), 32).unwrap())?
            .set(Section::published()?, &published)?;
        Ok::<_, BuildError>(tx.insert(insert).unwrap().unwrap())
    };
    let root = create("Library", None, true)?;
    let science = create("Science", Some(&root), true)?;
    let arts = create("Arts", Some(&root), true)?;
    let space = create("Space", Some(&science), true)?;
    let draft = create("Draft", Some(&root), false)?;
    create("Unlisted", Some(&draft), true)?;

    let page = PageLimit::new(12).unwrap();
    let visible = || {
        let mut sections = Section::select(page)?;
        sections
            .eq(&Section::published()?, &true)?
            .order_by(&Section::name()?, Order::Asc)?;
        Ok::<_, BuildError>(sections)
    };
    let shallow = visible()?.recursive(Section::children()?, root.id, 1)?;
    let rows = tx.all(shallow).unwrap();
    assert_eq!(
        rows.iter()
            .map(|v| (v.depth, v.record.id))
            .collect::<Vec<_>>(),
        [(0, root.id), (1, arts.id), (1, science.id)]
    );
    let hidden = visible()?.recursive(Section::children()?, draft.id, 3)?;
    assert!(tx.all(hidden).unwrap().is_empty());

    // Close the loop Library -> Science -> Space -> Library.
    let cycle = Section::update(Section::id()?, &root.id)?.set(Section::parent()?, &space.id)?;
    tx.update(cycle).unwrap().unwrap();
    let down = visible()?
        .recursive(Section::children()?, root.id, 63)?
        .select(Section::id()?)?;
    let visits = tx.all(down).unwrap();
    assert_eq!(
        visits
            .iter()
            .map(|v| (v.depth, v.record))
            .collect::<Vec<_>>(),
        [(0, root.id), (1, arts.id), (1, science.id), (2, space.id)]
    );
    let up = visible()?
        .recursive(Section::owner()?, space.id, 63)?
        .select(Section::id()?)?;
    let ancestors = tx.all(up).unwrap();
    assert_eq!(
        ancestors.iter().map(|v| v.record).collect::<Vec<_>>(),
        [space.id, science.id, root.id]
    );
    tx.rollback().unwrap();
    println!("Four visible sections. Both directions stopped at the cycle and skipped the unpublished branch.");
    Ok(())
}

fn main() {
    let db = Postgres::new(5432, "pack", "postgres").unwrap();
    let changes = migrations();
    db.migrate_to(&changes, 6).unwrap();
    exercise(&db).unwrap();
    upgrade_search(&db, &changes);
    full_page(&db).unwrap();
    top_loans(&db).unwrap();
    catalog_tree(&db).unwrap();
}
