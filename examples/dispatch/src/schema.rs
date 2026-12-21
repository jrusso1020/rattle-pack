//! Explicit administrative command for the disposable sandbox only.
use pack_model::database::Database;
use pack_model::schema::{BigInt, Change, Column, Kind, SchemaError, Table, Text};
use pack_model::Migration;
use pack_postgres::{Postgres, PostgresSchema};

fn migrations() -> Result<Vec<Migration>, SchemaError> {
    let id = Column::new("id", Kind::Identity);
    let status = Text::new().one_of(&["open", "doing", "done"]);
    let version = BigInt::new().positive();

    let projects = Table::new("projects")
        .column(id)
        .column(Column::new("name", Text::new().printable(64)).unique());
    let tickets = Table::new("tickets")
        .column(id)
        .add("project_id", BigInt::new().references("projects", "id"))
        .add("title", Text::new().printable(128))
        .add("priority", Text::new().one_of(&["normal", "high"]))
        .add("status", status.default_value("open"))
        .add("version", version.default_value(1));
    let activity = Table::new("activity")
        .add("ticket_id", BigInt::new().references("tickets", "id"))
        .add("version", version)
        .add("status", status)
        .primary_key(&["ticket_id", "version"]);

    let create = Migration::schema(
        1,
        "001_dispatch.sql",
        PostgresSchema,
        &[
            Change::Sql(CREATE_ROLE),
            Change::CreateTable(projects),
            Change::CreateTable(tickets),
            Change::Index {
                name: "tickets_by_project",
                table: "tickets",
                columns: &["project_id", "id"],
                unique: false,
            },
            Change::CreateTable(activity),
            Change::Sql(GRANTS),
        ],
    )?;
    Ok(vec![create])
}

pub fn run(apply: bool) -> u8 {
    let db = Postgres::new(5432, "pack", "postgres").unwrap();
    let changes = match migrations() {
        Ok(changes) => changes,
        Err(error) => {
            println!("Invalid schema: {:?}", error);
            return 1;
        }
    };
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

const CREATE_ROLE: &str =
    "-- Install only in a new, disposable database. The service owns no tables.
CREATE ROLE dispatch_app LOGIN;";

const GRANTS: &str = "GRANT CONNECT ON DATABASE pack TO dispatch_app;
GRANT USAGE ON SCHEMA public TO dispatch_app;
GRANT SELECT, INSERT (name) ON public.projects TO dispatch_app;
GRANT SELECT, INSERT (project_id, title, priority), UPDATE (status, version) ON public.tickets TO dispatch_app;
GRANT SELECT, INSERT ON public.activity TO dispatch_app;";
