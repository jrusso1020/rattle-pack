//! Typed models, queries, migrations and transactions for PostgreSQL.
//!
//! # Create and close a ticket
//!
//! Each project numbers its own tickets. Declare the two columns that identify
//! a ticket with [`model!`] and both directions of the relationship with
//! [`associations!`]. This example prints the SQL without opening a connection.
//!
//! ```
//! use pack_db::{associations, model, BuildError, Id};
//!
//! model! { pub struct Project("projects") { pub id: Id } }
//! model! {
//!     pub struct Ticket("tickets") {
//!         pub project: Id => "project_id",
//!         pub number: Id,
//!         pub closed: bool,
//!     }
//!     keys { pub identity(project, number); }
//! }
//! associations! { pub has_many Project::tickets(id) => Ticket::owner(project); }
//!
//! fn main() -> Result<(), BuildError> {
//!     let project = Project { id: Id::new(7).unwrap() };
//!     let number = Id::new(3).unwrap();
//!     let create = Project::tickets()?
//!         .insert_with_key(&project, &Ticket::identity()?, number)?
//!         .set(Ticket::closed()?, &false)?;
//!     let close = Project::tickets()?
//!         .update_by_key(project.id, Ticket::number()?, &number)?
//!         .guard(Ticket::closed()?, &false)?
//!         .set(Ticket::closed()?, &true)?;
//!
//!     println!("{}", create.statement()?.sql());
//!     println!("{}", close.statement()?.sql());
//!     Ok(())
//! }
//! ```
//!
//! The insert takes the project ID from `project`. The update can close only
//! ticket 3 in project 7. Enforce uniqueness on `(project_id, number)` and add
//! a foreign key to `projects.id` in your [migration](Migration).
//!
//! To run the writes, pass `create` to [`Database::insert`] and `close` to
//! [`Database::update_checked`]. Omit the two `println!` calls because
//! `statement()` consumes the builder. Use [`Database::transaction`] and
//! [`WriteSession`] when both writes must commit together.
//!
//! Keep ownership in the key. On an [`Update`], use `guard` for the expected
//! state. A successful close returns [`WriteOutcome::Applied`]. If no row
//! changes, a second query checks both IDs. If the ticket is still visible
//! in that project, the result is [`WriteOutcome::Conflict`]. Otherwise it is
//! [`WriteOutcome::Missing`], even when another project has a ticket 3.
//!
//! See [`Select`] for reads, [`schema`] for table definitions and [`postgres`]
//! for connection options.
//!
//! # Type checks by topic
//!
//! Expand a topic to see the rules. Examples marked as compile failures
//! demonstrate mistakes the compiler catches.
//!
//! <details>
//! <summary>Model fields, embedded values and identifiers</summary>
//!
//! A nullable member cannot identify an item in a list.
//!
//! ```compile_fail,E0277
//! use pack_db::{embed, Embedded, Id};
//! embed! { pub struct Stop { pub id: Option<Id> } }
//! let list = Embedded::new(Vec::<Stop>::new()).unwrap();
//! let _ = list.edit_items(Stop::id(), []);
//! ```
//!
//! Virtual fields are instance data and have no query column.
//!
//! ```compile_fail,E0599
//! use pack_db::{model, Id};
//! model! {
//!     pub struct Task("tasks") { pub id: Id }
//!     virtuals { pub selected: bool = false, }
//! }
//! let _ = Task::selected();
//! ```
//!
//! Range predicates require the declared endpoint type.
//!
//! ```compile_fail,E0308
//! use pack_db::{model, PgRange, Date};
//! model! { pub struct Pass("passes") { pub valid: PgRange<Date> } }
//! let _ = Pass::valid().unwrap().contains_value(&7_i64);
//! ```
//!
//! JSON paths compare against a JSON value, keeping strings and numbers distinct.
//!
//! ```compile_fail,E0308
//! use pack_db::{model, Jsonb};
//! model! { pub struct Shipment("shipments") { pub details: Jsonb } }
//! let _ = Shipment::details().unwrap().path_eq(&["room"], &7_i64);
//! ```
//!
//! Array operators accept only arrays of the column's element type.
//!
//! ```compile_fail,E0308
//! use pack_db::{model, PgArray};
//! model! { pub struct Route("routes") { pub rooms: Option<PgArray<i64>> } }
//! let labels = PgArray::from_values(vec![String::from("1")]).unwrap();
//! let _ = Route::rooms().unwrap().overlaps(&labels);
//! ```
//!
//! Optional text fields still need a declared byte limit.
//!
//! ```compile_fail
//! use pack_db::{model, Text};
//! model! { pub struct Book("books") { pub title: Option<Text> } }
//! ```
//!
//! Mapped enum fields cannot be assigned a different enum.
//!
//! ```compile_fail,E0308
//! use pack_db::{db_enum, model};
//! db_enum! { pub enum Stage { Active => "active" } }
//! db_enum! { pub enum Priority { High => "high" } }
//! model! { pub struct Task("tasks") { pub stage: Stage } }
//! let _ = Task::insert().unwrap().set(Task::stage().unwrap(), &Priority::High);
//! ```
//!
//! Labels and codes must be unambiguous and bindable.
//!
//! ```compile_fail
//! use pack_db::db_enum;
//! db_enum! { pub enum State { Active => "open", Pending => "open" } }
//! ```
//!
//! ```compile_fail
//! use pack_db::db_enum;
//! db_enum! { pub enum State: i64 { Active => 1, Pending => 1 } }
//! ```
//!
//! ```compile_fail
//! use pack_db::db_enum;
//! db_enum! { pub enum State { Active => "" } }
//! ```
//!
//! A UUID relationship requires a UUID on both sides, even when the
//! foreign field is optional.
//!
//! ```compile_fail,E0308
//! use pack_db::{associations, model, Id, Uuid};
//! model! { pub struct Edition("editions") { pub id: Uuid } }
//! model! { pub struct CopyRecord("copies") { pub edition: Option<Id> } }
//! associations! { pub has_many Edition::copies(id: Uuid) => CopyRecord::owner(edition?); }
//! ```
//!
//! Binary limits must fit the adapter's text parameter budget.
//!
//! ```compile_fail
//! use pack_db::{model, Binary};
//! model! { pub struct Cover("covers") { pub data: Binary(4096) } }
//! ```
//!
//! [LocalTimestamp] stores a calendar reading. Assigning a UTC instant
//! requires an explicit choice of local date and time.
//!
//! ```compile_fail,E0308
//! use pack_db::{model, LocalTimestamp, Timestamp};
//! model! { pub struct Booking("bookings") { pub cutoff: LocalTimestamp } }
//! let instant = Timestamp::from_unix_micros(0).unwrap();
//! let _ = Booking::insert().unwrap().set(Booking::cutoff().unwrap(), &instant);
//! ```
//!
//! </details>
//!
//! <details>
//! <summary>Transactions, callbacks, locking and streaming</summary>
//!
//! Each [TransactionPlan] step consumes the exact output type of the previous
//! step with [TransactionPlan::then] or borrows it with [TransactionPlan::tap].
//!
//! ```compile_fail,E0308
//! use pack_db::{Database, Id, Postgres, Text};
//! let db = Postgres::new(5432, "pack", "pack_app").unwrap();
//! let plan = db.plan("create", |_| Ok::<_, ()>(Id::new(1).unwrap()));
//! let _ = plan.then("label", |_, id| {
//!     let text: Text = id;
//!     Ok(text)
//! });
//! ```
//!
//! Running a plan consumes it. Calling [TransactionPlan::run] twice is a type error.
//!
//! ```compile_fail,E0382
//! use pack_db::{Database, Postgres};
//! let db = Postgres::new(5432, "pack", "pack_app").unwrap();
//! let plan = db.plan("write", |_| Ok::<_, ()>(()));
//! let _ = plan.run();
//! let _ = plan.run();
//! ```
//!
//! Callbacks can capture values from a write. They cannot retain the session.
//!
//! ```compile_fail,E0521
//! use pack_db::{Database, Postgres, Session};
//! let db = Postgres::new(5432, "pack", "pack_app").unwrap();
//! let _ = db.transaction_with_callbacks(|tx| {
//!     tx.after_commit(|| tx.query("SELECT 1", &[], 1).map(|_| ()));
//!     Ok::<_, ()>(())
//! });
//! ```
//!
//! Choose isolation for one transaction with [TransactionIsolation].
//! Savepoints inside it use the same snapshot rules.
//!
//! ```no_run
//! use pack_db::{model, Id, Isolation, PageLimit, Postgres, Session, TransactionIsolation};
//! model! { pub struct Book("books") { pub id: Id } }
//! let db = Postgres::new(5432, "pack", "pack_app").unwrap();
//! let books = Book::select(PageLimit::new(10).unwrap()).unwrap();
//! let page = db.transaction_at(Isolation::RepeatableRead, |tx| tx.all(books)).unwrap();
//! ```
//!
//! The driver accepts a typed level, never raw transaction control text.
//!
//! ```compile_fail,E0308
//! use pack_db::{Postgres, TransactionIsolation};
//! let db = Postgres::new(5432, "pack", "pack_app").unwrap();
//! let _ = db.begin_at("SERIALIZABLE");
//! ```
//!
//! Acquire row locks on a transaction. A standalone read would release them
//! before the protected work could begin.
//!
//! ```compile_fail,E0599
//! use pack_db::{model, Id, LockingSession, PageLimit, Postgres, RowLock};
//! model! { pub struct Job("jobs") { pub id: Id } }
//! let db = Postgres::new(5432, "pack", "pack_app").unwrap();
//! let jobs = Job::select(PageLimit::new(1).unwrap()).unwrap();
//! let _ = db.lock(jobs, RowLock::for_update());
//! ```
//!
//! Stream only inside a transaction, which owns the server cursor.
//!
//! ```compile_fail,E0599
//! use pack_db::{model, Id, PageLimit, Postgres, StreamingSession};
//! model! { pub struct Job("jobs") { pub id: Id } }
//! let mut db = Postgres::new(5432, "pack", "pack_app").unwrap();
//! let jobs = Job::select(PageLimit::new(8).unwrap()).unwrap();
//! let _ = db.stream_all(jobs, |job| std::ops::ControlFlow::Break(job.id));
//! ```
//!
//! </details>
//!
//! <details>
//! <summary>Filters, cursors and pagination</summary>
//!
//! The [model!] declaration ties a filter to both its model and its value type.
//! A title cannot be bound to an ID column.
//!
//! ```compile_fail,E0308
//! use pack_db::{model, Id, PageLimit, Text};
//! model! { pub struct Book("books") { pub id: Id, pub title: Text(128) } }
//! let mut query = Book::select(PageLimit::new(1).unwrap()).unwrap();
//! let title = Text::parse(b"History", 128).unwrap();
//! query.eq(&Book::id().unwrap(), &title).unwrap();
//! ```
//!
//! Single-column pages need an ID on the selected model.
//!
//! ```compile_fail,E0277
//! use pack_db::{model, Id, Order, PageLimit, Text};
//! model! { pub struct Book("books") { pub id: Id, pub title: Text(32) } }
//! let books = Book::select(PageLimit::new(10).unwrap()).unwrap();
//! let _ = books.batches(Book::title().unwrap(), Order::Asc, None);
//! ```
//!
//! ```compile_fail,E0277
//! use pack_db::{model, Id, Order, PageLimit};
//! model! { pub struct Book("books") { pub id: Id } }
//! model! { pub struct Author("authors") { pub id: Id } }
//! let books = Book::select(PageLimit::new(10).unwrap()).unwrap();
//! let _ = books.page_by(Author::id().unwrap(), Order::Asc, None);
//! ```
//!
//! A composite cursor cannot combine columns from different models.
//!
//! ```compile_fail,E0277
//! use pack_db::{model, Id, Order, PageLimit};
//! model! { pub struct Book("books") { pub id: Id } }
//! model! { pub struct Author("authors") { pub id: Id } }
//! let books = Book::select(PageLimit::new(10).unwrap()).unwrap();
//! let keys = (Book::id().unwrap(), Author::id().unwrap());
//! let _ = books.batches(keys, (Order::Asc, Order::Asc), None);
//! ```
//!
//! Checkpoint values must have the same types and order as the key.
//!
//! ```compile_fail,E0308
//! use pack_db::{model, Id, Order, PageLimit};
//! model! { pub struct Book("books") { pub id: Id, pub price: i64 } }
//! let books = Book::select(PageLimit::new(10).unwrap()).unwrap();
//! let keys = (Book::price().unwrap(), Book::id().unwrap());
//! let _ = books.page_by(keys, (Order::Desc, Order::Asc), Some((Id::new(1).unwrap(), 2_i64)));
//! ```
//!
//! Pattern filters accept only text columns.
//!
//! ```compile_fail,E0308
//! use pack_db::{model, Id, LikePattern, PageLimit, Text};
//! model! { pub struct Book("books") { pub id: Id } }
//! let mut query = Book::select(PageLimit::new(1).unwrap()).unwrap();
//! let term = Text::parse(b"1", 128).unwrap();
//! query.ilike(&Book::id().unwrap(), LikePattern::Contains(&term)).unwrap();
//! ```
//!
//! Even identically named keys belong to distinct record types.
//!
//! ```compile_fail,E0308
//! use pack_db::{model, Id, PageLimit};
//! model! { pub struct Book("books") { pub id: Id } }
//! model! { pub struct Author("authors") { pub id: Id } }
//! let mut query = Book::select(PageLimit::new(1).unwrap()).unwrap();
//! query.eq(&Author::id().unwrap(), &Id::new(1).unwrap()).unwrap();
//! ```
//!
//! A scope cannot compose predicates from unrelated models.
//!
//! ```compile_fail,E0308
//! use pack_db::{model, Id};
//! model! { pub struct Book("books") { pub id: Id } }
//! model! { pub struct Author("authors") { pub id: Id } }
//! let key = Id::new(1).unwrap();
//! let _ = Book::id().unwrap().eq(&key).or(Author::id().unwrap().eq(&key));
//! ```
//!
//! </details>
//!
//! <details>
//! <summary>Typed writes and nested changesets</summary>
//!
//! [Insert] checks the value type. [Update] also checks the model of the scope.
//!
//! ```compile_fail,E0308
//! use pack_db::{model, Id, Text};
//! model! { pub struct Book("books") { pub id: Id, pub title: Text(128) } }
//! let _ = Book::insert().unwrap().set(Book::title().unwrap(), &Id::new(1).unwrap());
//! ```
//!
//! ```compile_fail,E0308
//! use pack_db::{model, Id};
//! model! { pub struct Book("books") { pub id: Id } }
//! model! { pub struct Author("authors") { pub id: Id } }
//! let _ = Book::update(Author::id().unwrap(), &Id::new(1).unwrap());
//! ```
//!
//! A [HasMany] insert takes a parent record. Its update key must be a child column.
//!
//! ```compile_fail,E0308
//! use pack_db::{associations, model, Id};
//! model! { pub struct Author("authors") { pub id: Id } }
//! model! { pub struct Book("books") { pub id: Id, pub author: Id } }
//! associations! { pub has_many Author::books(id) => Book::writer(author); }
//! let id = Id::new(1).unwrap();
//! let book = Book { id, author: id };
//! let _ = Author::books().unwrap().insert(&book);
//! ```
//!
//! ```compile_fail,E0308
//! use pack_db::{associations, model, Id};
//! model! { pub struct Author("authors") { pub id: Id } }
//! model! { pub struct Book("books") { pub id: Id, pub author: Id } }
//! associations! { pub has_many Author::books(id) => Book::writer(author); }
//! let id = Id::new(1).unwrap();
//! let _ = Author::books().unwrap().update_by_key(id, Author::id().unwrap(), &id);
//! ```
//!
//! A [HasOne] write takes the declared parent, even when the child carries its key.
//!
//! ```compile_fail,E0308
//! use pack_db::{associations, model, Id};
//! model! { pub struct Member("members") { pub id: Id } }
//! model! { pub struct Card("cards") { pub owner: Id } }
//! associations! { pub has_one Member::card(id) => Card::member(owner); }
//! let card = Card { owner: Id::new(1).unwrap() };
//! let _ = Member::card().unwrap().update(&card);
//! ```
//!
//! A [Through] takes both loaded endpoints in traversal order.
//!
//! ```compile_fail,E0308
//! use pack_db::{associations, model, Id};
//! model! { pub struct Member("members") { pub id: Id } }
//! model! { pub struct Book("books") { pub id: Id } }
//! model! { pub struct Entry("entries") { pub member: Id, pub book: Id } }
//! associations! {
//!     pub has_many Member::entries(id) => Entry::reader(member);
//!     pub has_many Book::entries(id) => Entry::title(book);
//! }
//! let id = Id::new(1).unwrap();
//! let list = Member::entries().unwrap().through(Entry::title().unwrap());
//! let _ = list.attach(&Book { id }, &Member { id });
//! ```
//!
//! A deletion requires its own model's key and accepts no assignments.
//!
//! ```compile_fail,E0308
//! use pack_db::{model, Id};
//! model! { pub struct Book("books") { pub id: Id } }
//! model! { pub struct Author("authors") { pub id: Id } }
//! let _ = Book::delete(Author::id().unwrap(), &Id::new(1).unwrap());
//! ```
//!
//! ```compile_fail,E0599
//! use pack_db::{model, Id};
//! model! { pub struct Book("books") { pub id: Id } }
//! let id = Id::new(1).unwrap();
//! let delete = Book::delete(Book::id().unwrap(), &id).unwrap();
//! let _ = delete.set(Book::id().unwrap(), &id);
//! ```
//!
//! A [nested changeset](HasMany::nested) requires the child model's identity.
//!
//! ```compile_fail,E0308
//! use pack_db::{associations, model, Id, PageLimit};
//! model! { pub struct Album("albums") { pub id: Id } }
//! model! { pub struct Song("songs") { pub id: Id, pub album_id: Id } }
//! associations! { pub has_many Album::songs(id) => Song::owner(album_id); }
//! let songs = Album::songs().unwrap();
//! let _ = songs.nested(Album::id().unwrap(), PageLimit::new(8).unwrap());
//! ```
//!
//! Only a nullable foreign key can opt into unlinking in a [Nested] form.
//!
//! ```compile_fail,E0599
//! use pack_db::{associations, model, Id, PageLimit};
//! model! { pub struct Album("albums") { pub id: Id } }
//! model! { pub struct Song("songs") { pub id: Id, pub album_id: Id } }
//! associations! { pub has_many Album::songs(id) => Song::owner(album_id); }
//! let scope = Album::songs().unwrap().nested(Song::id().unwrap(), PageLimit::new(8).unwrap()).unwrap();
//! let _ = scope.allow_unlink();
//! ```
//!
//! A nullable composite link must mark every optional component.
//!
//! ```compile_fail,E0308
//! use pack_db::{associations, model, Id};
//! model! { pub struct Shelf("shelves") { pub org: Id, pub number: Id } }
//! model! { pub struct Book("books") { pub org: Option<Id>, pub shelf: Option<Id> } }
//! associations! { pub has_many Shelf::books(org, number) => Book::owner(org, shelf?); }
//! ```
//!
//! The optional marker must agree with the model declaration.
//!
//! ```compile_fail,E0308
//! use pack_db::{associations, model, Id};
//! model! { pub struct Member("members") { pub id: Id } }
//! model! { pub struct Book("books") { pub holder: Option<Id> } }
//! associations! { pub has_many Member::books(id) => Book::reader(holder); }
//! ```
//!
//! A numeric rule cannot validate a text field.
//!
//! ```compile_fail,E0308
//! use pack_db::{model, validate, Text};
//! model! {
//!     pub struct Book("books") {
//!         #[validate(validate::range(1..=5))]
//!         pub title: Text(128),
//!     }
//! }
//! ```
//!
//! </details>
//!
//! <details>
//! <summary>Relationships, joins and conflict targets</summary>
//!
//! A belongs-to selection already loads a parent and cannot be inverted.
//!
//! ```compile_fail,E0599
//! use pack_db::{associations, model, Id, PageLimit};
//! model! { pub struct Author("authors") { pub id: Id } }
//! model! { pub struct Book("books") { pub author: Id } }
//! associations! { pub has_many Author::books(id) => Book::owner(author); }
//! let page = PageLimit::new(2).unwrap();
//! let books = Book::select(page).unwrap()
//!     .preload(Book::owner().unwrap(), Author::select(page).unwrap());
//! let _ = books.with_inverse();
//! ```
//!
//! Date distances need an explicit interval unit.
//!
//! ```compile_fail,E0308
//! use pack_db::{model, Date, FrameBound::*, Order, Window};
//! model! { pub struct Sale("sales") { pub day: Date } }
//! let _ = Window::new().range_by(Sale::day().unwrap(), Order::Asc, Preceding(1), CurrentRow);
//! ```
//!
//! A composite self association requires the whole starting key.
//!
//! ```compile_fail,E0308
//! use pack_db::{associations, model, Id, PageLimit};
//! model! { pub struct Section("sections") { pub library: Id, pub number: Id, pub parent: Option<Id> } }
//! associations! { pub has_many Section::children(library, number) => Section::owner(library, parent?); }
//! let sections = Section::select(PageLimit::new(8).unwrap()).unwrap();
//! let _ = sections.recursive(Section::children().unwrap(), Id::new(1).unwrap(), 3);
//! ```
//!
//! A correlated comparison requires the same column value type on both sides.
//!
//! ```compile_fail,E0308
//! use pack_db::{model, Id, Text};
//! model! { pub struct Book("books") { pub id: Id, pub title: Text(64) } }
//! let _ = Book::id().unwrap().eq_outer(Book::title().unwrap());
//! ```
//!
//! Both sides of a set operation must project matching types in order.
//!
//! ```compile_fail,E0271
//! use pack_db::{model, Id, PageLimit, Text};
//! model! { pub struct Book("books") { pub id: Id, pub title: Text(64) } }
//! let page = PageLimit::new(2).unwrap();
//! let ids = Book::select(page).unwrap().project(Book::id().unwrap()).unwrap();
//! let titles = Book::select(page).unwrap().project(Book::title().unwrap()).unwrap();
//! let _ = ids.union(titles, page);
//! ```
//!
//! A membership subquery must project the type being compared.
//!
//! ```compile_fail,E0308
//! use pack_db::{model, Id, PageLimit, Text};
//! model! { pub struct Book("books") { pub id: Id, pub title: Text(64) } }
//! let books = Book::select(PageLimit::new(5).unwrap()).unwrap();
//! let _ = Book::id().unwrap().in_query(books, Book::title().unwrap());
//! ```
//!
//! Joined fields stay on their declared side of the join.
//!
//! ```compile_fail,E0277
//! use pack_db::{associations, model, Id, PageLimit};
//! model! { pub struct Author("authors") { pub id: Id } }
//! model! { pub struct Book("books") { pub author: Id } }
//! associations! { pub has_many Author::books(id) => Book::owner(author); }
//! let query = Author::select(PageLimit::new(2).unwrap()).unwrap()
//!     .left_join(Author::books().unwrap()).unwrap();
//! let _ = query.select(Book::author().unwrap(), Author::id().unwrap());
//! ```
//!
//! The next association must start on the latest model. To return to
//! the root, use a method ending in `_from_source`.
//!
//! ```compile_fail,E0277
//! use pack_db::{associations, model, Id, PageLimit};
//! model! { pub struct Author("authors") { pub id: Id } }
//! model! { pub struct Book("books") { pub author: Id } }
//! associations! { pub has_many Author::books(id) => Book::owner(author); }
//! let books = Author::select(PageLimit::new(2).unwrap()).unwrap()
//!     .left_join(Author::books().unwrap()).unwrap();
//! let _ = books.left_join(Author::books().unwrap());
//! ```
//!
//! Grouped join calculations must use columns on the right.
//!
//! ```compile_fail,E0277
//! use pack_db::{associations, model, Database, Id, PageLimit, Postgres};
//! model! { pub struct Author("authors") { pub id: Id } }
//! model! { pub struct Book("books") { pub author: Id } }
//! associations! { pub has_many Author::books(id) => Book::owner(author); }
//! fn counts(db: &Postgres<'_>) {
//!     let groups = Author::select(PageLimit::new(2).unwrap()).unwrap()
//!         .left_join(Author::books().unwrap()).unwrap()
//!         .group_by(Author::id().unwrap()).unwrap();
//!     let _ = db.grouped(groups, Author::id().unwrap().count());
//! }
//! ```
//!
//! A relationship condition must describe a row at the other end.
//!
//! ```compile_fail,E0308
//! use pack_db::{associations, model, Id};
//! model! { pub struct Author("authors") { pub id: Id } }
//! model! { pub struct Book("books") { pub author: Id } }
//! associations! { pub has_many Author::books(id) => Book::owner(author); }
//! let _ = Author::books().unwrap().exists_where(Author::id().unwrap().is_null());
//! ```
//!
//! Lowercase index expressions require a text column.
//!
//! ```compile_fail,E0308
//! use pack_db::{model, Conflict, Id};
//! model! { pub struct Book("books") { pub id: Id } }
//! let _ = Conflict::on_lower(Book::id().unwrap());
//! ```
//!
//! Conflict keys and replacement columns belong to the same model.
//!
//! ```compile_fail,E0308
//! use pack_db::{model, Conflict, Id, Text};
//! model! { pub struct Book("books") { pub id: Id } }
//! model! { pub struct Author("authors") { pub name: Text(64) } }
//! let _ = Conflict::on(Book::id().unwrap()).replace(Author::name().unwrap());
//! ```
//!
//! </details>
//!
//! <details>
//! <summary>Projections, aggregates and grouping</summary>
//!
//! Select scalar values or a typed tuple without constructing partial models.
//!
//! ```no_run
//! use pack_db::{model, Database, Id, PageLimit, Postgres, Text};
//! model! { pub struct Book("books") { pub id: Id, pub title: Text(64), pub pages: i64 } }
//! let db = Postgres::new(5432, "pack", "pack_app").unwrap();
//! let books = || Book::select(PageLimit::new(10).unwrap()).unwrap();
//! let titles: Vec<(Id, Text)> = db.pluck(books(), (Book::id().unwrap(), Book::title().unwrap())).unwrap();
//! let total: Option<i128> = db.aggregate_all(books(), Book::pages().unwrap().sum()).unwrap();
//! ```
//!
//! A projection belongs to the selected model.
//!
//! ```compile_fail,E0277
//! use pack_db::{model, Database, Id, PageLimit, Postgres};
//! model! { pub struct Book("books") { pub id: Id } }
//! model! { pub struct Author("authors") { pub id: Id } }
//! let books = Book::select(PageLimit::new(10).unwrap()).unwrap();
//! let db = Postgres::new(5432, "pack", "pack_app").unwrap();
//! let _ = db.pluck(books, Author::id().unwrap());
//! ```
//!
//! A row projection cannot mix ordinary columns and aggregates.
//!
//! ```compile_fail,E0277
//! use pack_db::{model, Database, Id, PageLimit, Postgres};
//! model! { pub struct Book("books") { pub id: Id, pub pages: i64 } }
//! let books = Book::select(PageLimit::new(10).unwrap()).unwrap();
//! let db = Postgres::new(5432, "pack", "pack_app").unwrap();
//! let _ = db.pluck(books, (Book::id().unwrap(), Book::pages().unwrap().sum()));
//! ```
//!
//! Only signed integer fields support sums.
//!
//! ```compile_fail,E0599
//! use pack_db::{model, Text};
//! model! { pub struct Book("books") { pub title: Text(64) } }
//! let _ = Book::title().unwrap().sum();
//! ```
//!
//! Grouping keys and measures belong to one model. Ordinary fields cannot
//! stand in for calculations, even if their values happen to be numeric.
//!
//! ```compile_fail,E0277
//! use pack_db::{model, Database, Id, PageLimit, Postgres};
//! model! { pub struct Book("books") { pub author: Id, pub pages: i64 } }
//! let db = Postgres::new(5432, "pack", "pack_app").unwrap();
//! let books = Book::select(PageLimit::new(5).unwrap()).unwrap();
//! let authors = books.group_by(Book::author().unwrap()).unwrap();
//! let _ = db.grouped(authors, Book::pages().unwrap());
//! ```
//!
//! A condition on another model cannot enter the report.
//!
//! ```compile_fail,E0308
//! use pack_db::{model, Id, PageLimit};
//! model! { pub struct Book("books") { pub author: Id } }
//! model! { pub struct Author("authors") { pub id: Id } }
//! let books = Book::select(PageLimit::new(5).unwrap()).unwrap();
//! let mut authors = books.group_by(Book::author().unwrap()).unwrap();
//! let _ = authors.having(Author::id().unwrap().count().gte(&2));
//! ```
//!
//! Counts take unsigned thresholds.
//!
//! ```compile_fail,E0308
//! use pack_db::{model, Id};
//! model! { pub struct Book("books") { pub author: Id } }
//! let _ = Book::author().unwrap().count().gt(&-1_i64);
//! ```
//!
//! </details>
//!
//! <details>
//! <summary>Preloads, join records and key declarations</summary>
//!
//! The final ordering key for a per-parent preload belongs to the child model.
//!
//! ```compile_fail,E0308
//! use pack_db::{associations, model, Id, Order, PageLimit};
//! model! { pub struct Member("members") { pub id: Id } }
//! model! { pub struct Book("books") { pub id: Id, pub holder: Id } }
//! associations! { pub has_many Member::books(id) => Book::reader(holder); }
//! let page = PageLimit::new(2).unwrap();
//! let readers = Member::select(page).unwrap();
//! let books = Book::select(page).unwrap();
//! let _ = readers.preload_per_parent(Member::books().unwrap(), books, Member::id().unwrap(), Order::Asc);
//! ```
//!
//! A nested preload must follow the declared child model.
//!
//! ```compile_fail,E0277
//! use pack_db::{associations, model, Id, PageLimit};
//! model! { pub struct Member("members") { pub id: Id } }
//! model! { pub struct Book("books") { pub holder: Id } }
//! associations! { pub has_many Member::books(id) => Book::reader(holder); }
//! let page = PageLimit::new(10).unwrap();
//! let readers = Member::select(page).unwrap();
//! let _ = readers.preload(Member::books().unwrap(), Member::select(page).unwrap());
//! ```
//!
//! A many-to-many join record must have a required key at both ends.
//!
//! ```compile_fail,E0271
//! use pack_db::{associations, model, Id, Uuid};
//! model! { pub struct Shelf("shelves") { pub id: Uuid } }
//! model! { pub struct Book("books") { pub id: Id } }
//! model! { pub struct Entry("entries") { pub shelf: Option<Uuid>, pub book: Id } }
//! associations! {
//!     pub has_many Shelf::entries(id: Uuid) => Entry::owner(shelf?);
//!     pub has_many Book::entries(id) => Entry::item(book);
//! }
//! let _ = Book::entries().unwrap().through(Entry::owner().unwrap());
//! ```
//!
//! Both keys of a join record keep their declared types, in traversal order.
//!
//! ```compile_fail,E0308
//! use pack_db::{associations, model, Id, Uuid};
//! model! { pub struct Shelf("shelves") { pub id: Uuid } }
//! model! { pub struct Book("books") { pub id: Id } }
//! model! { pub struct Entry("entries") { pub shelf: Uuid, pub book: Id } }
//! associations! {
//!     pub has_many Shelf::entries(id: Uuid) => Entry::owner(shelf);
//!     pub has_many Book::entries(id) => Entry::item(book);
//! }
//! let list = Shelf::entries().unwrap().through(Entry::item().unwrap());
//! let _ = list.attach_by_keys(Id::new(1).unwrap(), Uuid::from_bytes([0; 16]));
//! ```
//!
//! A field cannot be both database-generated and assignable on insert.
//!
//! ```compile_fail
//! use pack_db::{model, Id};
//! model! { pub struct Customer("customers") { #[generated] #[insert_only] pub id: Id } }
//! ```
//!
//! A lock version must be a required Id.
//!
//! ```compile_fail
//! use pack_db::{model, Id};
//! model! { pub struct Draft("drafts") { #[lock_version] pub version: Option<Id> } }
//! ```
//!
//! A model can declare only one lock version.
//!
//! ```compile_fail
//! use pack_db::{model, Id};
//! model! {
//!     pub struct Draft("drafts") {
//!         #[lock_version] pub first: Id,
//!         #[lock_version] pub second: Id,
//!     }
//! }
//! ```
//!
//! An automatic update timestamp must be a required Timestamp.
//!
//! ```compile_fail
//! use pack_db::{model, Timestamp};
//! model! { pub struct Record("records") { #[updated_at] pub modified: Option<Timestamp> } }
//! ```
//!
//! Unknown field options are errors, even on otherwise writable records.
//!
//! ```compile_fail
//! use pack_db::{model, Id};
//! model! { pub struct Customer("customers") { #[genrated] pub id: Id } }
//! ```
//!
//! A join starts on the declared source model.
//!
//! ```compile_fail,E0277
//! use pack_db::{associations, model, Id, PageLimit};
//! model! { pub struct Book("books") { pub author: Id } }
//! model! { pub struct Author("authors") { pub id: Id } }
//! associations! { pub has_many Author::books(id) => Book::writer(author); }
//! let books = Book::select(PageLimit::new(5).unwrap()).unwrap();
//! let _ = books.inner_join(Author::books().unwrap());
//! ```
//!
//! Extra ON conditions belong to the joined model.
//!
//! ```compile_fail,E0308
//! use pack_db::{associations, model, Id, PageLimit};
//! model! { pub struct Book("books") { pub author: Id } }
//! model! { pub struct Author("authors") { pub id: Id } }
//! associations! { pub has_many Author::books(id) => Book::writer(author); }
//! let books = Book::select(PageLimit::new(5).unwrap()).unwrap();
//! let mut query = books.left_join(Book::writer().unwrap()).unwrap();
//! let _ = query.on(Book::author().unwrap().is_not_null());
//! ```
//! A two-column record key requires both components.
//!
//! ```compile_fail,E0308
//! use pack_db::{model, Id};
//! model! {
//!     pub struct Issue("issues") { pub team: Id, pub number: Id }
//!     keys { pub identity(team, number); }
//! }
//! let _ = Issue::identity().unwrap().delete(Id::new(1).unwrap());
//! ```
//!
//! </details>
pub mod postgres;

mod savepoint;
pub use pack_model::database::{
    CallbackError, CallbackTransaction, Database, LockingSession, PlanError, PlanResult, PlanSteps,
    SandboxError, SandboxResult, SandboxSession, SavepointError, SavepointSession, Session,
    StreamingSession, TransactionError, TransactionIsolation, TransactionPlan, TransactionReport,
};
pub use pack_model::migration_modules;
pub use pack_model::{
    associations, cast, count_rows, db_enum, embed, migration, model, schema, validate, Aggregate,
    Aggregates, ArrayElement, AssociationKey, AtDepth, BatchCursor, BelongsTo, Binary, BindValue,
    BuildError, BulkInsertDescriptor, BulkResult, BulkSession, BulkStatement, CastValue, Changeset,
    CheckedWriteResult, ChildChange, Column, CompositeBelongsTo, CompositeHasMany, CompositeNested,
    CompositeNestedChangeset, Conflict, ConstraintKind, Correlation, Creation, CreationResult, Cte,
    CtePage, CursorKey, CustomField, Date, Decimal, Delete, Dialect, Edit, EmbedChange, EmbedError,
    EmbedField, EmbedListError, EmbedPatch, EmbedSegment, EmbedValue, Embedded, EmbeddedRecord,
    Entity, FetchError, FieldCode, FieldError, FieldPage, FieldWrite, Fields, ForeignKey,
    FrameBound, FrameExclusion, FrameMode, GroupBy, GroupedRows, HasMany, HasOne, Having, Id,
    Inner, Insert, Inverse, Join, JoinKeys, JoinPath, JoinedFields, JoinedPage, JoinedPageFields,
    Jsonb, KeyPair, KeyTriple, KeyedBelongsTo, KeyedHasMany, KeyedNested, KeyedNestedChangeset,
    Left, LikePattern, LinkChanges, LinkSession, Loaded, LoadedParents, LoadedThrough,
    LocalTimestamp, Migration, Model, Navigation, Nested, NestedCast, NestedChangeset, NestedDraft,
    NestedError, NestedResult, NestedScope, NestedWrite, NestedWriteError, OptionalColumn,
    OptionalQuery, Order, Over, PageLimit, Param, Params, PathFields, PgArray, PgRange, Pluck,
    Predicate, Preload, PreloadError, PreloadMany, Projected, Projection, Query, RangeElement,
    RangeInterval, Ranking, RawRow, RawRows, ReadQuery, RecordKey, Recursive, ReplaceError,
    ReplaceResult, ReturningResult, ReturningSession, Row, RowError, Select, SetPair, Siblings,
    SingleQuery, Subquery, Table, Text, TextEncoding, Through, Time, Timestamp, TransportError,
    TransportKind, TransportValue, Update, Uuid, Window, WindowQuery, WithChild, WithChildren,
    WithParent, WithRelations, WriteDescriptor, WriteError, WriteKind, WriteOutcome, WriteResult,
    WriteSession, WriteStatement,
};
pub use postgres::{
    ConcurrentIndexError, ExplainError, Isolation, PlanKind, Postgres, PostgresSchema, QueryPlan,
    RowLock,
};

#[cfg(test)]
mod association_tests;
#[cfg(test)]
mod model_tests;
#[cfg(test)]
mod write_tests;

#[cfg(test)]
mod conflict_tests;
#[cfg(test)]
mod creation_tests;
#[cfg(test)]
mod embed_tests;
#[cfg(test)]
mod jsonb_tests;
#[cfg(test)]
mod projection_tests;
#[cfg(test)]
mod range_tests;

#[cfg(test)]
mod join_tests;

#[cfg(test)]
mod callback_tests;
#[cfg(test)]
mod plan_tests;
#[cfg(test)]
mod test_session;

#[cfg(test)]
mod nested_tests;

#[cfg(test)]
mod link_tests;
