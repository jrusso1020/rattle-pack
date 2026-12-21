//! A database API for Rattle applications. Define migrations with [schema],
//! read typed records with [Select] and run transactions through [Database].
//! PostgreSQL is the first driver. See [postgres] for driver-specific types.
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
pub mod postgres;

pub use pack_model::database::{Database, Session, TransactionError};
pub use pack_model::{
    associations, migration, model, schema, BelongsTo, BindValue, BuildError, Changeset, Column,
    Dialect, FetchError, FieldCode, FieldError, HasMany, Id, Insert, Loaded, LoadedParents,
    Migration, Model, Order, PageLimit, Param, PreloadError, Query, RawRow, RawRows, Row, RowError,
    Select, Table, Text, Update, WriteError, WriteResult, WriteSession, WriteStatement,
};
pub use postgres::{Postgres, PostgresSchema};

#[cfg(test)]
mod model_tests;
#[cfg(test)]
mod write_tests;
