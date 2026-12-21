//! A database API for Rattle applications. Define migrations with [schema],
//! read typed records with [Select] and run transactions through [Database].
//! PostgreSQL is the first driver. See [postgres] for driver-specific types.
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
//! Conflict keys and replacement columns belong to the same model.
//!
//! ```compile_fail,E0308
//! use pack_db::{model, Conflict, Id, Text};
//! model! { pub struct Book("books") { pub id: Id } }
//! model! { pub struct Author("authors") { pub name: Text(64) } }
//! let _ = Conflict::on(Book::id().unwrap()).replace(Author::name().unwrap());
//! ```
pub mod postgres;

mod savepoint;
pub use pack_model::database::{
    Database, LockingSession, SavepointError, SavepointSession, Session, TransactionError,
    TransactionIsolation,
};
pub use pack_model::{
    associations, cast, migration, model, schema, validate, BelongsTo, BindValue, BuildError,
    BulkResult, BulkSession, BulkStatement, CastValue, Changeset, Column, Conflict, ConstraintKind,
    Creation, CreationResult, Delete, Dialect, Edit, FetchError, FieldCode, FieldError, ForeignKey,
    HasMany, HasOne, Id, Insert, LikePattern, Loaded, LoadedParents, LoadedThrough, Migration,
    Model, Order, PageLimit, Param, Params, Predicate, PreloadError, Query, RawRow, RawRows,
    ReturningResult, ReturningSession, Row, RowError, Select, Table, Text, Through, Update,
    WriteError, WriteResult, WriteSession, WriteStatement,
};
pub use postgres::{Isolation, Postgres, PostgresSchema, RowLock};

#[cfg(test)]
mod association_tests;
#[cfg(test)]
mod model_tests;
#[cfg(test)]
mod write_tests;

#[cfg(test)]
mod creation_tests;
