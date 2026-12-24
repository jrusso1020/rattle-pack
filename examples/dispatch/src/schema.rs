//! Explicit administrative command for the disposable sandbox only.
use pack_db::schema::{
    AlterColumn, BigInt, Change, Column, DefaultValue, Index, IndexMethod, Kind, OperatorClass,
    SchemaError, Table, Text, Uuid,
};
use pack_db::{Database, Migration, Postgres, PostgresSchema};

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
            Change::CreateIndex(
                Index::new("tickets_by_project", "tickets")
                    .key("project_id")
                    .key("id"),
            ),
            Change::CreateTable(activity),
            Change::Sql(GRANTS),
        ],
    )?;
    // Set the default after adding a nullable column. Version 1 activity has
    // no recorded instant, so applying this migration must not invent one.
    let time = Migration::schema(
        2,
        "002_activity_time.sql",
        PostgresSchema,
        &[
            Change::AddColumn(
                "activity",
                Column::new("occurred_at", Kind::Timestamp { default_now: false }).nullable(),
            ),
            Change::AlterColumn(
                "activity",
                "occurred_at",
                AlterColumn::SetDefault(DefaultValue::CurrentTimestamp),
            ),
            Change::Sql(
                "REVOKE INSERT ON public.activity FROM dispatch_app;
GRANT INSERT (ticket_id, version, status) ON public.activity TO dispatch_app;",
            ),
        ],
    )?;
    let identifiers = Migration::schema(
        3,
        "003_public_id.sql",
        PostgresSchema,
        &[Change::AddColumn(
            "tickets",
            Column::new("public_id", Uuid::new().generated()).unique(),
        )],
    )?;
    let lookup = Migration::reversible_schema(
        4,
        "tickets_by_project_status",
        PostgresSchema,
        &[Change::CreateIndex(
            Index::new("tickets_by_project_status", "tickets")
                .key("project_id")
                .key("status")
                .key("id"),
        )],
        &[Change::DropIndex("tickets_by_project_status")],
    )?;
    // This disposable database owns pg_trgm. Never adopt a shared installation.
    let search = Migration::reversible_schema(
        5,
        "tickets_by_title",
        PostgresSchema,
        &[
            Change::CreateExtension("pg_trgm"),
            Change::CreateIndex(
                Index::new("tickets_by_title", "tickets")
                    .using(IndexMethod::Gin)
                    .key(OperatorClass::GinTrgm("public").on("title")),
            ),
        ],
        &[
            Change::DropIndex("tickets_by_title"),
            Change::DropExtension("pg_trgm"),
        ],
    )?;
    Ok(vec![create, time, identifiers, lookup, search])
}

pub enum Mode {
    Status,
    Snapshot,
    Export,
    Apply,
    Through(usize),
    RevertTo(usize),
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
        Mode::Status => {
            match db.extension_status("pg_trgm") {
                Ok(status) => println!("pg_trgm: {:?}", status),
                Err(error) => {
                    eprintln!("Extension status failed: {:?}", error);
                    return 1;
                }
            }
            db.migration_status(&changes)
        }
        Mode::Export => {
            return match db.export_schema(&changes) {
                Ok(()) => 0,
                Err(error) => {
                    eprintln!("Schema export failed: {:?}", error);
                    1
                }
            };
        }
        Mode::Snapshot => {
            return match db.schema_snapshot("public", &changes) {
                Ok(snapshot) => {
                    print!("{}", snapshot.as_str());
                    0
                }
                Err(error) => {
                    eprintln!("Schema snapshot failed: {:?}", error);
                    1
                }
            };
        }
        Mode::Apply => db.migrate(&changes),
        Mode::Through(version) => db.migrate_to(&changes, version),
        Mode::RevertTo(version) => db.revert_to(&changes, version),
    };
    match result {
        Ok(report) => {
            println!(
                "Schema version {}. Applied {}, pending {}.",
                report.current(),
                report.applied().len(),
                report.pending().len()
            );
            for entry in report.reverted().iter().rev() {
                println!("Reverted {} {}", entry.version, entry.name);
            }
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
