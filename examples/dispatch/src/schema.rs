//! Explicit administrative command for the disposable sandbox only.
use pack_model::database::Database;
use pack_model::Migration;
use pack_postgres::Postgres;

pub fn run(apply: bool) -> u8 {
    let db = Postgres::new(5432, "pack", "postgres").unwrap();
    let changes = [Migration::new(
        1,
        "001_dispatch.sql",
        include_str!("migrations/001_dispatch.sql"),
    )];
    let result = if apply {
        db.migrate(&changes)
    } else {
        db.migration_status(&changes)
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
