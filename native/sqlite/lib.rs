//! PROVISIONAL native package API; requires independent library verification.
// Bridge the audited staged-root imports without copying or editing driver logic.
use pack_db;
use pack_model;
mod boundary;
mod driver;
mod adapter;
pub use adapter::{Sqlite, SqliteSession};
