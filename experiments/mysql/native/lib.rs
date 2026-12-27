//! Provisional public native adapter; full package verification remains pending.
use pack_db;
mod boundary;
mod driver;
mod adapter;
mod plan;
mod error;
use boundary::Connection;
pub use error::Error;
pub use adapter::{Mysql, MysqlSession};
