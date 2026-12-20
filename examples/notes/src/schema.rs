//! Explicit administrative command for the disposable sandbox only.
use pack_model::database::Database;
use pack_model::Migration;
use pack_postgres::Postgres;

pub enum Mode {
    Status,
    Apply,
    Through(usize),
}

pub fn run(mode: Mode) -> u8 {
    let db = Postgres::new(5432, "pack", "postgres").unwrap();
    let changes = [
        Migration::new(1, "001_notes.sql", include_str!("migrations/001_notes.sql")),
        Migration::new(
            2,
            "002_created_at.sql",
            include_str!("migrations/002_created_at.sql"),
        ),
    ];
    let result = match mode {
        Mode::Status => db.migration_status(&changes),
        Mode::Apply => db.migrate(&changes),
        Mode::Through(version) => db.migrate_to(&changes, version),
    };
    match result {
        Ok(report) => {
            println!(
                "Schema version {}. Applied {}, pending {}.",
                report.current(),
                report.applied().len(),
                report.pending().len()
            );
            for entry in report.pending() {
                println!("Pending {} {}", entry.version, entry.name);
            }
            0
        }
        Err(error) => {
            println!("Migration failed: {:?}", error);
            1
        }
    }
}
