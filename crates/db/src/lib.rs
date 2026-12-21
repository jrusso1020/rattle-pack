//! A database API for Rattle applications. Define migrations with [schema],
//! read typed records with [Select] and run transactions through [Database].
//! PostgreSQL is the first driver. See [postgres] for driver-specific types.
pub mod postgres;

pub use pack_model::database::{Database, Session, TransactionError};
pub use pack_model::{
    migration, schema, BelongsTo, BindValue, BuildError, Changeset, Column, Dialect, FetchError,
    FieldCode, FieldError, HasMany, Id, Loaded, LoadedParents, Migration, Model, Order, PageLimit,
    Param, PreloadError, Query, RawRow, RawRows, Row, RowError, Select, Table, Text,
};
pub use postgres::{Postgres, PostgresSchema};
