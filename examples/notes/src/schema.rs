//! Explicit administrative command for the disposable sandbox only.
use pack_model::database::Database;
use pack_model::schema::{Change, Column, Kind, SchemaError, Table, Text};
use pack_model::Migration;
use pack_postgres::{Postgres, PostgresSchema};

fn migrations() -> Result<Vec<Migration>, SchemaError> {
    let notes = Table::new("notes")
        .add("id", Kind::Identity)
        .add("body", Text::new().printable(256));
    let create = Migration::schema(
        1,
        "001_notes.sql",
        PostgresSchema,
        &[
            Change::Sql(CREATE_ROLE),
            Change::CreateTable(notes),
            Change::Sql(GRANTS),
        ],
    )?;
    let timestamp = Column::new("created_at", Kind::Timestamp { default_now: true });
    let date = Migration::schema(
        2,
        "002_created_at.sql",
        PostgresSchema,
        &[Change::AddColumn("notes", timestamp)],
    )?;
    Ok(vec![create, date])
}

pub enum Mode {
    Status,
    Apply,
    Through(usize),
}

pub fn run(mode: Mode) -> u8 {
    let db = Postgres::new(5432, "pack", "postgres").unwrap();
    let changes = match migrations() {
        Ok(changes) => changes,
        Err(error) => {
            println!("Invalid schema: {:?}", error);
            return 1;
        }
    };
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

const CREATE_ROLE: &str = "-- Apply to an empty, disposable database named pack.
CREATE ROLE pack_app LOGIN;";

const GRANTS: &str = "GRANT CONNECT ON DATABASE pack TO pack_app;
GRANT USAGE ON SCHEMA public TO pack_app;
GRANT SELECT, INSERT (body) ON public.notes TO pack_app;";
