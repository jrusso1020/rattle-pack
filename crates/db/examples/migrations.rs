//! A consumer of the public database API. Use a fresh disposable database.
use pack_db::migration::MigrationError;
use pack_db::postgres::Error;
use pack_db::schema::{BigInt, Change, Column, Kind, Table, Text as SqlText, Uuid as SqlUuid};
use pack_db::{
    associations, model, Binary, BuildError, Database, Id, LikePattern, Migration, Order,
    PageLimit, Postgres, PostgresSchema, Text, TransactionError, Uuid, WriteError, WriteSession,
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
    let pages = db.all(ranked).unwrap();
    for page in pages {
        assert_eq!(page.children.len(), usize::from(page.record.id == first.id));
    }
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
    assert!(db.migrate(&changes).unwrap().applied().is_empty());
}
