//! A consumer of the public database API. Use a fresh disposable database.
use pack_db::migration::MigrationError;
use pack_db::postgres::catalog::{ConstraintType, Generation};
use pack_db::postgres::{Error, QueryKind, QueryLog};
use pack_db::schema::{
    BigInt, Change, Column, ForeignKey, Kind, Table, Text as SqlText, Uuid as SqlUuid,
};
use pack_db::{
    associations, model, Binary, BuildError, Database, Id, LikePattern, Migration, Order,
    PageLimit, Postgres, PostgresSchema, Session, Text, Timestamp, TransactionError, Uuid,
    WriteError, WriteSession,
};

model! {
    pub struct Original("books") {
        pub id: Id,
        pub title: Text(128),
    }
}

model! {
    pub struct Book("books") {
        pub id: Id,
        pub title: Text(128),
        pub author: Option<Text>(64),
    }
}

fn exercise_writes(db: &Postgres<'_>, title: &Text) {
    let first = Id::new(1).unwrap();
    let second = Id::new(2).unwrap();
    let insert = Book::insert()
        .unwrap()
        .set(Book::id().unwrap(), &second)
        .unwrap()
        .set(Book::title().unwrap(), title)
        .unwrap()
        .set_null(Book::author().unwrap())
        .unwrap();
    let saved = db.insert(insert).unwrap().unwrap();
    assert!(saved.author.is_none());
    let unchanged = saved
        .edit(Book::id().unwrap())
        .unwrap()
        .set(Book::title().unwrap(), title)
        .unwrap()
        .set_null(Book::author().unwrap())
        .unwrap();
    assert!(unchanged.into_update().is_none());

    let author = Text::parse(b"Ada's name; $2", 64).unwrap();
    let edit = saved
        .edit(Book::id().unwrap())
        .unwrap()
        .set(Book::title().unwrap(), title)
        .unwrap()
        .set(Book::author().unwrap(), &author)
        .unwrap();
    assert!(!edit.changed(&Book::title().unwrap()));
    assert!(edit.changed(&Book::author().unwrap()));
    let update = edit.into_update().unwrap();
    assert_eq!(db.update(update).unwrap().unwrap().author, Some(author));

    // The scope is deliberately non-unique. Neither edit may survive.
    let broad = Book::update(Book::title().unwrap(), title)
        .unwrap()
        .set_null(Book::author().unwrap())
        .unwrap();
    assert!(matches!(
        db.update(broad),
        Err(TransactionError::Rollback {
            operation: WriteError::Adapter(Error::TooManyRows),
            ..
        })
    ));
    let mut credited = Book::select(PageLimit::new(2).unwrap()).unwrap();
    credited.is_not_null(&Book::author().unwrap()).unwrap();
    assert_eq!(db.all(credited).unwrap().len(), 2);
    // Both books have the title "Ada's book". Only the explicit pattern
    // treats _ as a single character and % as a sequence.
    for (pattern, expected) in [("A_a%", 2), ("a_a%", 0)] {
        let term = Text::parse(pattern.as_bytes(), 128).unwrap();
        let mut books = Book::select(PageLimit::new(2).unwrap()).unwrap();
        books
            .like(&Book::title().unwrap(), LikePattern::Wildcards(&term))
            .unwrap();
        assert_eq!(db.all(books).unwrap().len(), expected);
    }
    let clear = Book::update(Book::id().unwrap(), &first)
        .unwrap()
        .set_null(Book::author().unwrap())
        .unwrap();
    assert!(db.update(clear).unwrap().unwrap().author.is_none());
    // NOT (author = ...) still excludes NULL. Include anonymous books explicitly.
    let author = Book::author().unwrap();
    let different = author.eq(&Text::parse(b"Unknown", 64).unwrap()).negate();
    let mut named = Book::select(PageLimit::new(2).unwrap()).unwrap();
    named.filter(different.clone()).unwrap();
    assert_eq!(db.optional(named).unwrap().unwrap().id, second);
    let mut either = Book::select(PageLimit::new(2).unwrap()).unwrap();
    either
        .filter(different.or(author.is_null()).unwrap())
        .unwrap();
    assert_eq!(db.all(either).unwrap().len(), 2);
    let mut anonymous = Book::select(PageLimit::new(2).unwrap()).unwrap();
    anonymous.is_null(&Book::author().unwrap()).unwrap();
    assert_eq!(db.optional(anonymous).unwrap().unwrap().id, first);
    println!(
        "Bound edits and explicit NULL passed. Too many returned rows aborted the transaction."
    );
}

model! {
    pub struct Edition("editions") {
        pub id: Uuid,
        pub book: Id => "book_id",
        pub catalog_id: Option<Uuid>,
    }
}

model! {
    pub struct BookCopy("book_copies") {
        pub id: Uuid,
        pub edition: Option<Uuid> => "edition_id",
        pub available: bool,
    }
}

model! {
    pub struct Cover("covers") {
        pub edition: Uuid => "edition_id",
        pub caption: Text(64),
    }
}

associations! {
    pub has_many Edition::copies(id: Uuid) => BookCopy::owner(edition?);
    pub has_one Edition::cover(id: Uuid) => Cover::owner(edition);
}

fn editions() -> Migration {
    let table = Table::new("editions")
        .add("id", SqlUuid::new().generated())
        .add("book_id", BigInt::new().references("books", "id"))
        .column(Column::new("catalog_id", SqlUuid::new()).nullable())
        .primary_key(&["id"]);
    let owner = SqlUuid::new().references("editions", "id");
    let copies = Table::new("book_copies")
        .add("id", SqlUuid::new().generated())
        .column(Column::new("edition_id", owner).nullable())
        .add("available", Kind::Boolean(Some(true)))
        .primary_key(&["id"]);
    let covers = Table::new("covers")
        .add("edition_id", owner)
        .add("caption", SqlText::new().printable(64))
        .primary_key(&["edition_id"]);
    Migration::schema(
        4,
        "editions",
        PostgresSchema,
        &[
            Change::CreateTable(table),
            Change::CreateTable(copies),
            Change::CreateTable(covers),
        ],
    )
    .unwrap()
}

fn exercise_editions(db: &Postgres<'_>) -> Result<(), BuildError> {
    let book = Id::new(1).unwrap();
    let key = Edition::id()?;
    let external = Edition::catalog_id()?;
    let assigned = key.cast(b"00000000-0000-0000-0000-000000000001").unwrap();
    let imported = || {
        Edition::insert()?
            .set(Edition::book()?, &book)?
            .set(key, &assigned)?
            .set_null(external)
    };
    let first = db.insert(imported()?).unwrap().unwrap();
    assert_eq!(first.id, assigned);
    assert!(first.catalog_id.is_none());
    let duplicate = imported()?.on_conflict_do_nothing(key)?;
    assert!(db.insert(duplicate).unwrap().is_none());

    let insert = Edition::insert()?.set(Edition::book()?, &book)?;
    let generated = db.insert(insert).unwrap().unwrap();
    // Every v4 UUID sorts after the assigned key, even with all leading bits zero.
    assert!(generated.id > assigned);
    assert_eq!(generated.id.as_bytes()[6] >> 4, 4);
    let catalog = external
        .cast(b"00112233-4455-6677-8899-AABBCCDDEEFF")
        .unwrap();
    let change = generated.edit(key)?.set(external, &catalog)?;
    let saved = db.update(change.into_update().unwrap()).unwrap().unwrap();
    assert_eq!((saved.id, saved.catalog_id), (generated.id, Some(catalog)));

    let one = PageLimit::new(1).unwrap();
    let mut scan = Edition::select(one)?.batches(key, Order::Asc, None)?;
    assert_eq!(db.next_batch(&mut scan).unwrap().unwrap()[0].id, assigned);
    assert_eq!(
        db.next_batch(&mut scan).unwrap().unwrap()[0].id,
        generated.id
    );
    assert!(db.next_batch(&mut scan).unwrap().is_none());
    let mut query = Edition::select(one)?;
    query.eq(&external, &catalog)?;
    assert_eq!(db.pluck_one(query, key).unwrap(), Some(generated.id));
    exercise_copies(db, &first, &saved)?;
    println!("Assigned and generated UUID keys survived a duplicate import, edit and scan.");
    Ok(())
}

fn exercise_copies(db: &Postgres<'_>, first: &Edition, second: &Edition) -> Result<(), BuildError> {
    let key = BookCopy::id()?;
    let missing = Edition::copies()?.insert_by_key(Uuid::from_bytes([255; 16]))?;
    assert!(db.insert(missing).unwrap().is_none());
    let copy = db
        .insert(Edition::copies()?.insert(first)?)
        .unwrap()
        .unwrap();
    let extra = Edition::copies()?.insert_by_key(first.id)?;
    assert!(db.insert(extra).unwrap().is_some());
    let loose = BookCopy::insert()?.set_null(BookCopy::edition()?)?;
    assert!(db.insert(loose).unwrap().unwrap().edition.is_none());
    let caption = Text::parse(b"First printing", 64).unwrap();
    let cover = Edition::cover()?
        .insert_by_key(first.id)?
        .set(Cover::caption()?, &caption)?;
    assert_eq!(db.insert(cover).unwrap().unwrap().edition, first.id);

    for edition in [second, first] {
        let update = Edition::copies()?
            .update_by_key(edition.id, key, &copy.id)?
            .set(BookCopy::available()?, &false)?;
        let saved = db.update(update).unwrap();
        assert_eq!(saved.is_some(), edition.id == first.id);
    }
    let wrong = Edition::copies()?.delete_by_key(second.id, key, &copy.id)?;
    assert!(db.delete(wrong).unwrap().is_none());
    let remove = Edition::copies()?.delete_by_key(first.id, key, &copy.id)?;
    let rollback = db.transaction(|tx| {
        assert_eq!(tx.delete(remove).unwrap().unwrap().id, copy.id);
        Err::<(), Uuid>(copy.id)
    });
    assert!(matches!(rollback, Err(TransactionError::Operation(id)) if id == copy.id));

    let limit = PageLimit::new(4).unwrap();
    let mut all = BookCopy::select(limit)?;
    all.order_by(&key, Order::Asc)?;
    let joined = db.all(all.left_join(BookCopy::owner()?)?).unwrap();
    assert_eq!(joined.len(), 3);
    assert_eq!(
        joined.iter().filter(|(_, owner)| owner.is_none()).count(),
        1
    );
    for (item, owner) in joined {
        assert_eq!(item.edition, owner.map(|edition| edition.id));
    }
    let nested = BookCopy::select(limit)?.preload(BookCopy::owner()?, Edition::select(limit)?);
    let mut editions = Edition::select(limit)?;
    editions.order_by(&Edition::id()?, Order::Asc)?;
    let loaded = db
        .all(editions.preload(Edition::copies()?, nested))
        .unwrap();
    assert_eq!(loaded[0].children.len(), 2);
    assert!(loaded[1].children.is_empty());
    for child in &loaded[0].children {
        assert_eq!(child.parent.as_ref().unwrap().id, first.id);
    }
    let covers = db
        .all(Edition::select(limit)?.preload(Edition::cover()?, Cover::select(limit)?))
        .unwrap();
    for item in covers {
        assert_eq!(item.child.is_some(), item.record.id == first.id);
    }
    let one = PageLimit::new(1).unwrap();
    let ranked = Edition::select(limit)?.preload_per_parent(
        Edition::copies()?,
        BookCopy::select(one)?,
        key,
        Order::Asc,
    )?;
    // Reuse the edition for every matching copy, even with a nullable key.
    let log = QueryLog::new(4).unwrap();
    let mut tx = db.with_query_log(&log).begin().unwrap();
    let pages = tx.all(ranked.with_inverse()).unwrap();
    assert_eq!(pages.len(), 2);
    for page in pages {
        assert_eq!(page.children.len(), usize::from(page.record.id == first.id));
        for copy in page.children {
            assert_eq!(copy.record.edition, Some(page.record.id));
            assert!(std::sync::Arc::ptr_eq(&page.record, &copy.parent));
        }
    }
    tx.rollback().unwrap();
    let batch = log.drain();
    assert_eq!(batch.dropped, 0);
    let kinds: Vec<_> = batch.events.iter().map(|event| event.kind).collect();
    assert_eq!(
        kinds,
        [
            QueryKind::Begin,
            QueryKind::Select,
            QueryKind::Select,
            QueryKind::Rollback
        ]
    );
    assert_eq!(batch.events[1].rows, Some(2));
    assert_eq!(batch.events[2].rows, Some(1));
    println!("Loaded editions and copies with shared owners in two SELECTs.");
    let joined = db
        .all(Cover::select(limit)?.inner_join(Cover::owner()?)?)
        .unwrap();
    assert_eq!(joined[0].1.id, first.id);
    println!("UUID ownership, optional links, joined reads, nested preloads and rollback passed.");
    Ok(())
}

// This projection is available after the v5 upgrade. The v4 Cover stays
// usable by old readers and by the earlier migration exercise.
model! {
    pub struct CoverArt("covers") {
        #[insert_only]
        pub edition: Uuid => "edition_id",
        pub thumbnail: Option<Binary>(4095),
    }
}

fn thumbnails() -> Migration {
    let image = Column::new("thumbnail", Kind::Binary(4095)).nullable();
    Migration::schema(
        5,
        "cover_art",
        PostgresSchema,
        &[Change::AddColumn("covers", image)],
    )
    .unwrap()
}

fn exercise_thumbnails(db: &Postgres<'_>) -> Result<(), BuildError> {
    let one = PageLimit::new(1).unwrap();
    let thumbnail = CoverArt::thumbnail()?;
    let mut missing = CoverArt::select(one)?;
    missing.is_null(&thumbnail)?;
    let old = db.optional(missing).unwrap().unwrap();
    assert!(old.thumbnail.is_none());

    let empty = thumbnail.cast(b"").unwrap();
    let edit = old.edit(CoverArt::edition()?)?.set(thumbnail, &empty)?;
    let cleared = db.update(edit.into_update().unwrap()).unwrap().unwrap();
    assert_eq!(cleared.thumbnail, Some(empty));

    // Fill the complete text parameter budget with a repeatable byte pattern.
    let bytes: Vec<u8> = (0..4095).map(|i| (i % 256) as u8).collect();
    let image = thumbnail.cast(&bytes).unwrap();
    let edit = cleared.edit(CoverArt::edition()?)?.set(thumbnail, &image)?;
    let saved = db.update(edit.into_update().unwrap()).unwrap().unwrap();
    assert_eq!(saved.thumbnail.as_ref(), Some(&image));
    assert!(saved
        .edit(CoverArt::edition()?)?
        .set(thumbnail, &image)?
        .into_update()
        .is_none());
    let mut same = CoverArt::select(one)?;
    same.eq(&thumbnail, &image)?;
    assert_eq!(
        db.pluck_one(same, thumbnail.optional()).unwrap(),
        Some(Some(image))
    );
    println!("Upgraded a NULL thumbnail, stored empty bytes, then read all 4095 bytes back.");
    Ok(())
}

// The archive intentionally reuses public table names and book IDs.
model! {
    pub struct ArchivedBook("archive", "books") {
        pub id: Id,
        pub title: Text(128),
    }
}
model! {
    pub struct ArchivedEdition("archive", "editions") {
        #[generated]
        pub id: Id,
        pub book: Id => "book_id",
        pub label: Text(64),
    }
}
associations! {
    pub has_many ArchivedBook::editions(id) => ArchivedEdition::owner(book);
}

fn archive() -> Migration {
    let books = Table::new("books")
        .add("id", BigInt::new().positive())
        .add("title", SqlText::new().printable(128))
        .primary_key(&["id"]);
    let editions = Table::new("editions")
        .add("id", Kind::Identity)
        .add("book_id", BigInt::new().references("books", "id"));
    Migration::schema(
        6,
        "archive",
        PostgresSchema::in_schema("archive"),
        &[
            Change::Sql("CREATE SCHEMA archive;"),
            Change::CreateTable(books),
            Change::Index {
                name: "books_by_title",
                table: "books",
                columns: &["title"],
                unique: false,
                predicate: None,
            },
            Change::CreateTable(editions),
            Change::AddColumn(
                "editions",
                Column::new("label", SqlText::new().printable(64)),
            ),
        ],
    )
    .unwrap()
}

fn exercise_archive(db: &Postgres<'_>) -> Result<(), BuildError> {
    let id = Id::new(1).unwrap();
    let title = ArchivedBook::title()?.cast(b"Archived book").unwrap();
    let book = ArchivedBook::insert()?
        .set(ArchivedBook::id()?, &id)?
        .set(ArchivedBook::title()?, &title)?;
    let saved = db.insert(book).unwrap().unwrap();
    let label = ArchivedEdition::label()?.cast(b"Draft").unwrap();
    let edition = |owner| {
        ArchivedBook::editions()?
            .insert_by_key(owner)?
            .set(ArchivedEdition::label()?, &label)
    };
    // ID 2 exists only in public.books.
    assert!(db.insert(edition(Id::new(2).unwrap())?).unwrap().is_none());
    let copy = db.insert(edition(id)?).unwrap().unwrap();
    let published = ArchivedEdition::label()?.cast(b"Published").unwrap();
    let update = ArchivedBook::editions()?
        .update_by_key(id, ArchivedEdition::id()?, &copy.id)?
        .set(ArchivedEdition::label()?, &published)?;
    db.update(update).unwrap().unwrap();
    let one = PageLimit::new(1).unwrap();
    let editions = db
        .children(
            &ArchivedBook::editions()?,
            &saved,
            ArchivedEdition::select(one)?,
        )
        .unwrap();
    assert_eq!(editions[0].label, published);
    let joined = ArchivedEdition::select(one)?
        .inner_join(ArchivedEdition::owner()?)?
        .select(ArchivedEdition::label()?, ArchivedBook::title()?)?;
    assert_eq!(db.all(joined).unwrap(), vec![(published, title)]);
    println!("Archive associations stayed in their schema despite matching public names and IDs.");
    Ok(())
}

model! {
    pub struct Shelf("shelves") {
        pub library: Id => "library_id",
        pub number: Id,
    }
    keys { pub identity(library, number); }
}

model! {
    pub struct Volume("volumes") {
        pub library: Id => "library_id",
        pub shelf: Id => "shelf_no",
        pub number: Id,
        pub title: Text(64),
    }
    keys {
        pub identity(library, number);
        pub on_shelf(library, shelf, number);
    }
}

associations! {
    pub has_many Shelf::volumes(library, number) => Volume::location(library, shelf);
}

fn shelves() -> Migration {
    let shelves = Table::new("shelves")
        .add("library_id", BigInt::new().positive())
        .add("number", BigInt::new().positive())
        .primary_key(&["library_id", "number"]);
    let volumes = Table::new("volumes")
        .add("library_id", BigInt::new().positive())
        .add("shelf_no", BigInt::new().positive())
        .add("number", BigInt::new().positive())
        .add("title", SqlText::new().printable(64))
        .primary_key(&["library_id", "number"]);
    Migration::schema(
        7,
        "shelves",
        PostgresSchema,
        &[
            Change::CreateTable(shelves),
            Change::CreateTable(volumes),
            Change::AddForeignKey(ForeignKey::new(
                "volume_shelf",
                "volumes",
                "shelves",
                &[("library_id", "library_id"), ("shelf_no", "number")],
            )),
        ],
    )
    .unwrap()
}

fn exercise_shelves(db: &Postgres<'_>) -> Result<(), BuildError> {
    let one = Id::new(1).unwrap();
    let two = Id::new(2).unwrap();
    let seven = Id::new(7).unwrap();
    let eight = Id::new(8).unwrap();
    let volumes = Shelf::volumes()?;
    let on_shelf = Volume::on_shelf()?;
    let title = Text::parse(b"Original", 64).unwrap();
    // Each component repeats. Only the pair identifies a shelf.
    for (library, number, volume) in [(one, one, seven), (two, one, seven), (one, two, eight)] {
        let insert = Shelf::identity()?.insert((library, number))?;
        let shelf = db.insert(insert).unwrap().unwrap();
        let insert = volumes
            .insert_with_key(&shelf, &on_shelf, volume)?
            .set(Volume::title()?, &title)?;
        db.insert(insert).unwrap().unwrap();
    }
    let key = (one, one);
    let shelf = db
        .optional(Shelf::identity()?.select(key)?)
        .unwrap()
        .unwrap();
    let volume = db
        .optional(volumes.select(&shelf, PageLimit::new(3).unwrap())?)
        .unwrap()
        .unwrap();
    assert_eq!(Volume::identity()?.value(&volume)?, (one, seven));

    let edited = Text::parse(b"Revised", 64).unwrap();
    // The volume exists in this library, but the shelf is wrong.
    let misplaced = (one, two, seven);
    assert!(db.optional(on_shelf.select(misplaced)?).unwrap().is_none());
    let change = on_shelf.update(misplaced)?.set(Volume::title()?, &edited)?;
    assert!(db.update(change).unwrap().is_none());
    assert!(db.delete(on_shelf.delete(misplaced)?).unwrap().is_none());
    let update = volumes
        .update_by_key((two, one), Volume::number()?, &seven)?
        .set(Volume::title()?, &edited)?;
    let revised = db.update(update).unwrap().unwrap();
    assert_eq!(on_shelf.value(&revised)?, (two, one, seven));
    assert_eq!(revised.title, edited);
    let owner = db
        .optional(Volume::location()?.select(&revised)?)
        .unwrap()
        .unwrap();
    assert_eq!(Shelf::identity()?.value(&owner)?, (two, one));

    // Every shelf has one volume. Partitioning by either field alone drops one.
    let limit = PageLimit::new(1).unwrap();
    let books = Volume::select(limit)?.preload(Volume::location()?, Shelf::select(limit)?);
    let tree = Shelf::select(PageLimit::new(3).unwrap())?.preload_per_parent(
        Shelf::volumes()?,
        books,
        Volume::number()?,
        Order::Desc,
    )?;
    let loaded = db.all(tree).unwrap();
    assert_eq!(loaded.len(), 3);
    for shelf in loaded {
        assert_eq!(shelf.children.len(), 1);
        let key = Shelf::identity()?;
        assert_eq!(
            key.value(&shelf.record)?,
            key.value(&shelf.children[0].parent)?
        );
    }

    let wrong_shelf = volumes.delete_by_key((one, one), Volume::number()?, &eight)?;
    assert!(db.delete(wrong_shelf).unwrap().is_none());
    let remove = volumes.delete_by_key((one, two), Volume::number()?, &eight)?;
    assert!(db.delete(remove).unwrap().is_some());

    // Each component exists separately. This pair does not.
    let missing = Shelf {
        library: two,
        number: two,
    };
    let orphan = volumes
        .insert(&missing)?
        .set(Volume::number()?, &eight)?
        .set(Volume::title()?, &title)?;
    assert!(matches!(
        db.insert(orphan),
        Err(TransactionError::Operation(WriteError::Adapter(
            Error::Constraint(_)
        )))
    ));
    println!("Shared shelf and volume numbers stayed scoped to the library.");
    Ok(())
}

fn read_shelves(db: &Postgres<'_>) -> Result<(), BuildError> {
    let one = Id::new(1).unwrap();
    let two = Id::new(2).unwrap();
    let seven = Id::new(7).unwrap();
    let page = PageLimit::new(8).unwrap();
    let shelves = [
        Shelf {
            library: two,
            number: one,
        },
        Shelf {
            library: one,
            number: two,
        },
    ];
    // The existing (1,1) volume must not appear in this off-diagonal batch.
    let groups = db
        .children_many(&Shelf::volumes()?, &shelves, Volume::select(page)?)
        .unwrap();
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].parent, (two, one));
    assert_eq!(groups[0].rows.len(), 1);
    assert_eq!(groups[0].rows[0].number, seven);
    assert!(groups[1].rows.is_empty());

    let mut copies = Volume::select(page)?;
    copies.order_by(&Volume::library()?, Order::Desc)?;
    let copies = db.all(copies).unwrap();
    let mut owners = Shelf::select(page)?;
    owners.order_by(&Shelf::library()?, Order::Asc)?;
    let loaded = db.parents(&Volume::location()?, &copies, owners).unwrap();
    assert_eq!(loaded.child_to_parent, [1, 0]);

    let mut empty = Shelf::select(page)?;
    empty.filter(Shelf::volumes()?.missing()?)?;
    let unused = db.optional(empty).unwrap().unwrap();
    assert_eq!(Shelf::identity()?.value(&unused)?, (one, two));

    let mut filled = Shelf::select(page)?;
    filled.filter(Shelf::volumes()?.exists_where(Volume::number()?.eq(&seven))?)?;
    let mut joined = filled.inner_join(Shelf::volumes()?)?;
    joined.on(Volume::library()?.eq(&two))?;
    let titles = joined.select(Shelf::library()?, Volume::title()?)?;
    let rows = db.all(titles).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, two);
    assert_eq!(rows[0].1.as_bytes(), b"Revised");

    let report = Shelf::select(page)?
        .left_join(Shelf::volumes()?)?
        .group_by((Shelf::library()?, Shelf::number()?))?;
    let counts = db.grouped(report, Volume::number()?.count()).unwrap();
    assert_eq!(counts, [((one, one), 1), ((one, two), 0), ((two, one), 1)]);
    println!("Composite joins, ownership batches and empty shelf counts agree.");
    Ok(())
}

// Version eight keeps the previous model usable and adds a sortable priority.
model! {
    pub struct RankedVolume("volumes") {
        pub library: Id => "library_id",
        pub shelf: Id => "shelf_no",
        pub number: Id,
        pub title: Text(64),
        pub priority: i64,
    }
}
associations! {
    pub has_many Shelf::ranked(library, number) => RankedVolume::owner(library, shelf);
}

fn volume_priorities() -> Migration {
    Migration::schema(
        8,
        "volume_priorities",
        PostgresSchema,
        &[Change::AddColumn(
            "volumes",
            Column::new("priority", BigInt::new().default_value(1)),
        )],
    )
    .unwrap()
}

fn page_shelves(db: &Postgres<'_>) -> Result<(), BuildError> {
    let one = Id::new(1).unwrap();
    let two = Id::new(2).unwrap();
    let seven = Id::new(7).unwrap();
    let eight = Id::new(8).unwrap();
    let title = Text::parse(b"Next", 64).unwrap();
    let ranked = Shelf::ranked()?;
    // Number 6 sorts behind the tie on priority, despite its smaller number.
    for library in [one, two] {
        let shelf = Shelf {
            library,
            number: one,
        };
        for (number, priority) in [(eight, 1), (Id::new(6).unwrap(), 0)] {
            let insert = ranked
                .insert(&shelf)?
                .set(RankedVolume::number()?, &number)?
                .set(RankedVolume::title()?, &title)?
                .set(RankedVolume::priority()?, &priority)?;
            db.insert(insert).unwrap().unwrap();
        }
    }
    let pages = || {
        Shelf::select(PageLimit::new(3).unwrap())?.join_per_parent(
            Shelf::ranked()?,
            RankedVolume::select(PageLimit::new(1).unwrap())?,
            (RankedVolume::priority()?, RankedVolume::number()?),
            (Order::Desc, Order::Asc),
        )
    };
    let first = db.all(pages()?).unwrap();
    assert_eq!(first.len(), 3);
    let last = &first[0].children[0];
    assert_eq!((last.priority, last.number), (1, seven));
    let mut next = pages()?;
    next.after(
        Shelf::identity()?.value(&first[0].record)?,
        (last.priority, last.number),
    )?;
    let rows = db
        .all(next.select(
            (Shelf::library()?, Shelf::number()?),
            RankedVolume::number()?,
        )?)
        .unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].record, (one, one));
    assert_eq!(rows[0].children, [eight]);
    assert_eq!(rows[1].record, (one, two));
    assert!(rows[1].children.is_empty());
    assert_eq!(rows[2].record, (two, one));
    assert_eq!(rows[2].children, [seven]);
    println!("Resumed one shelf across a tie. The other library and empty shelf stayed put.");

    // Among shortlisted titles, pick the highest priority, then the lowest
    // number. Only the first library has a shortlisted number 7.
    let library = RankedVolume::library()?;
    let shelf = RankedVolume::shelf()?;
    let number = RankedVolume::number()?;
    let priority = RankedVolume::priority()?;
    let eligible = RankedVolume::title()?.is_in(&[Text::parse(b"Original", 64).unwrap(), title])?;
    let same_shelf = library.eq_outer(library).and(shelf.eq_outer(shelf))?;
    let wins_tie = priority.eq_outer(priority).and(number.lt_outer(number))?;
    let ahead = priority.gt_outer(priority).or(wins_tie)?;
    let better = same_shelf.and(ahead)?.and(eligible.clone())?.exists()?;
    let mut picks = RankedVolume::select(PageLimit::new(8).unwrap())?;
    picks
        .filter(eligible)?
        .filter(better.negate())?
        .order_by(&library, Order::Asc)?;
    let winners = db.pluck(picks, (library, shelf, number)).unwrap();
    assert_eq!(winners, [(one, one, seven), (two, one, eight)]);
    println!("Correlated shortlist kept each library's own winner across a priority tie.");
    Ok(())
}

model! {
    pub struct Publication("archive", "publications") {
        #[generated]
        pub id: Id,
        pub book: Id => "book_id",
        pub status: Text(64),
        pub recorded: Option<Timestamp> => "recorded_at",
    }
}

fn publications(require_history: bool) -> Migration {
    use pack_db::schema::{AlterColumn, DefaultValue};
    let mut changes = vec![
        Change::RenameTable {
            from: "editions",
            to: "publications",
        },
        Change::RenameColumn {
            table: "publications",
            from: "label",
            to: "status",
        },
        Change::AlterColumn(
            "publications",
            "status",
            AlterColumn::SetDefault(DefaultValue::Text("Draft")),
        ),
        Change::AddColumn(
            "publications",
            Column::new("recorded_at", Kind::Timestamp { default_now: false }).nullable(),
        ),
        Change::AlterColumn(
            "publications",
            "recorded_at",
            AlterColumn::SetDefault(DefaultValue::CurrentTimestamp),
        ),
    ];
    // A default for future publications cannot supply a historical timestamp.
    if require_history {
        changes.push(Change::AlterColumn(
            "publications",
            "recorded_at",
            AlterColumn::SetNotNull,
        ));
    }
    Migration::schema(
        9,
        "publications",
        PostgresSchema::in_schema("archive"),
        &changes,
    )
    .unwrap()
}

fn evolve_archive(db: &Postgres<'_>, changes: &mut Vec<Migration>) -> Result<(), BuildError> {
    changes.push(publications(true));
    assert!(matches!(
        db.migrate(changes),
        Err(TransactionError::Operation(MigrationError::Install {
            version: 9,
            ..
        }))
    ));
    changes.pop();
    assert_eq!(db.migration_status(changes).unwrap().current(), 8);
    let page = PageLimit::new(2).unwrap();
    let original = db.all(ArchivedEdition::select(page)?).unwrap();
    assert_eq!(original.len(), 1);
    assert_eq!(original[0].label.as_bytes(), b"Published");

    // Version 9 was never recorded. Correct it and retry the same upgrade.
    changes.push(publications(false));
    assert_eq!(db.migrate(changes).unwrap().current(), 9);
    let rows = db.all(Publication::select(page)?).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, original[0].id);
    assert_eq!(rows[0].book, original[0].book);
    assert_eq!(rows[0].status, original[0].label);
    assert!(rows[0].recorded.is_none());
    let mut tx = db.begin().unwrap();
    let draft = Publication::insert()?.set(Publication::book()?, &rows[0].book)?;
    let inserted = tx.insert(draft).unwrap().unwrap();
    assert_eq!(inserted.status.as_bytes(), b"Draft");
    assert!(inserted.recorded.is_some());
    tx.rollback().unwrap();
    println!("Rejected NOT NULL restored version 8. Version 9 preserved the original publication and defaulted only the new one.");
    Ok(())
}

fn inspect_catalog(db: &Postgres<'_>, changes: &[Migration]) {
    let public = db.inspect_schema("public").unwrap();
    assert!(public.table("pack_migrations").is_none());
    let volumes = public.table("volumes").unwrap();
    assert!(volumes.constraints.iter().any(|c| {
        c.name == "volume_shelf" && c.kind == ConstraintType::ForeignKey && c.validated
    }));

    // The migration version is shared, even though these tables are not.
    let archive = db.schema_snapshot("archive", changes).unwrap();
    assert_eq!(archive.version(), 9);
    assert!(archive.schema().table("editions").is_none());
    let publications = archive.schema().table("publications").unwrap();
    let time = publications
        .columns
        .iter()
        .find(|c| c.name == "recorded_at")
        .unwrap();
    assert!(time.nullable);
    assert!(matches!(&time.generation, Generation::Default(sql) if sql == "CURRENT_TIMESTAMP"));
    assert!(!archive.as_str().contains("Archived book"));
    println!("Live catalog found the composite shelf key and the archive timestamp default.");
}

fn reverse_indexes(db: &Postgres<'_>, changes: &mut Vec<Migration>) {
    changes.push(
        Migration::reversible_schema(
            10,
            "by_author",
            PostgresSchema,
            &[Change::Index {
                name: "books_by_author",
                table: "books",
                columns: &["author"],
                unique: false,
                predicate: None,
            }],
            &[Change::DropIndex("books_by_author")],
        )
        .unwrap(),
    );
    changes.push(
        Migration::new(
            11,
            "rename_index",
            "ALTER INDEX public.books_by_author RENAME TO by_author",
        )
        .with_down("ALTER INDEX public.by_author RENAME TO books_by_author"),
    );
    assert_eq!(db.migrate(changes).unwrap().current(), 11);

    // A failed drop after undoing the rename must restore the index name
    // and the version 11 ledger row. The correct retry needs both.
    let mut broken = changes.clone();
    broken[9] = broken[9]
        .clone()
        .with_down("DROP INDEX public.missing_index");
    assert!(matches!(
        db.revert_to(&broken, 9),
        Err(TransactionError::Operation(MigrationError::Revert {
            version: 10,
            ..
        }))
    ));
    assert_eq!(db.migration_status(changes).unwrap().current(), 11);
    let report = db.revert_to(changes, 9).unwrap();
    assert_eq!(report.current(), 9);
    assert_eq!(report.reverted().len(), 2);
    assert_eq!(report.reverted()[0].name, "by_author");
    assert_eq!(report.reverted()[1].name, "rename_index");
    assert!(db.revert_to(changes, 9).unwrap().reverted().is_empty());
    println!(
        "Failed reversal preserved both versions. Retry reverted the rename and index together."
    );
}

fn main() {
    let db = Postgres::new(5432, "pack", "postgres").unwrap();
    let create = Migration::new(
        1,
        "create_books",
        "CREATE TABLE public.books (id integer PRIMARY KEY, title text NOT NULL)",
    );
    let author = Migration::new(
        2,
        "add_author",
        "ALTER TABLE public.books ADD COLUMN author text DEFAULT 'Unknown; anonymous'",
    );
    let mut changes = vec![create, author];

    // The test harness also exercises two installers racing on a fresh database.
    let status = db.migration_status(&changes).unwrap();
    let mode = std::env::args().nth(1);
    if mode.as_deref() == Some("--status") {
        println!(
            "Current {}, pending {}",
            status.current(),
            status.pending().len()
        );
        return;
    }
    let install = db.migrate_to(&changes, 1).unwrap();
    if mode.as_deref() == Some("--install") {
        println!("Installed {}", install.applied().len());
        return;
    }
    assert_eq!(install.pending().len(), 1);
    let title = Text::parse(b"Ada's book", 128).unwrap();
    let insert = Original::insert()
        .unwrap()
        .set(Original::id().unwrap(), &Id::new(1).unwrap())
        .unwrap()
        .set(Original::title().unwrap(), &title)
        .unwrap();
    assert_eq!(db.insert(insert).unwrap().unwrap().title, title);
    let upgrade = db.migrate(&changes).unwrap();
    assert_eq!(upgrade.applied().len(), 1);
    let rows = db
        .select(
            "SELECT title, author FROM public.books WHERE id = 1",
            &[],
            1,
        )
        .unwrap();
    assert!(rows[0][0].as_deref() == Some(b"Ada's book".as_slice()));
    assert!(rows[0][1].as_deref() == Some(b"Unknown; anonymous".as_slice()));
    assert_eq!(db.migrate(&changes).unwrap().applied().len(), 0);
    println!("Preserved the original book through version 2. Repeat applied zero changes.");

    exercise_writes(&db, &title);

    // The first new version and the first statement of the next version
    // must both roll back when the final statement fails.
    let index = Migration::new(
        3,
        "by_title",
        "CREATE INDEX books_by_title ON public.books (title)",
    );
    // Keep installed SQL byte-for-byte. New versions can use typed changes.
    // Only the live catalog knows that version 1 already added title.
    let broken = Migration::schema(
        4,
        "broken",
        PostgresSchema,
        &[
            Change::AddColumn(
                "books",
                Column::new("partial_change", Kind::Boolean(Some(false))),
            ),
            Change::AddColumn("books", Column::new("title", SqlText::new()).nullable()),
        ],
    )
    .unwrap();
    changes.push(index);
    changes.push(broken);
    assert!(matches!(
        db.migrate(&changes),
        Err(TransactionError::Operation(MigrationError::Install {
            version: 4,
            ..
        }))
    ));
    changes.pop();
    assert_eq!(db.migration_status(&changes).unwrap().current(), 2);
    let intact = db
        .select(
            "SELECT 1 FROM public.books WHERE id = 1
        AND to_regclass('public.books_by_title') IS NULL
        AND NOT EXISTS (SELECT FROM information_schema.columns
          WHERE table_schema='public' AND table_name='books' AND column_name='partial_change')",
            &[],
            1,
        )
        .unwrap();
    assert_eq!(intact.len(), 1);
    let edited = Migration::new(1, "create_books", "SELECT 1");
    assert!(matches!(
        db.migrate(&[edited, changes[1].clone()]),
        Err(TransactionError::Operation(MigrationError::Diverged {
            version: 1
        }))
    ));
    assert_eq!(db.migrate(&changes).unwrap().current(), 3);
    println!("Failed batch left neither schema changes nor versions. Drift rejected. Recovery reached version 3.");
    changes.push(editions());
    assert_eq!(db.migrate(&changes).unwrap().current(), 4);
    exercise_editions(&db).unwrap();
    changes.push(thumbnails());
    assert_eq!(db.migrate(&changes).unwrap().current(), 5);
    exercise_thumbnails(&db).unwrap();
    changes.push(archive());
    assert_eq!(db.migrate(&changes).unwrap().current(), 6);
    exercise_archive(&db).unwrap();
    changes.push(shelves());
    assert_eq!(db.migrate(&changes).unwrap().current(), 7);
    exercise_shelves(&db).unwrap();
    read_shelves(&db).unwrap();
    changes.push(volume_priorities());
    assert_eq!(db.migrate(&changes).unwrap().current(), 8);
    page_shelves(&db).unwrap();
    evolve_archive(&db, &mut changes).unwrap();
    assert!(db.migrate(&changes).unwrap().applied().is_empty());
    reverse_indexes(&db, &mut changes);
    inspect_catalog(&db, &changes);
}
