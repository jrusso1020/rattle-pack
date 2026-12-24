//! Register reviewed modules in version order and rebuild the application.
use pack_db as db;

db::migration_modules!(v0005);
