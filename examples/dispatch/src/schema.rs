//! Explicit administrative command for the disposable sandbox only.
use pack_db::postgres::cli;
use pack_db::schema::{
    AlterColumn, BigInt, Change, Column, DefaultValue, Index, Kind, SchemaError, Table, Text, Uuid,
};
use pack_db::{Migration, Postgres, PostgresSchema};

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
    let mut changes = vec![create, time, identifiers, lookup];
    crate::migrations::append_to(&mut changes)?;
    Ok(changes)
}

pub fn run(args: &[String]) -> u8 {
    let db = Postgres::new(5432, "pack", "postgres").unwrap();
    let changes = match migrations() {
        Ok(changes) => changes,
        Err(error) => {
            eprintln!("Invalid schema: {:?}", error);
            return 1;
        }
    };
    if args == ["--migration-status"] {
        match db.extension_status("pg_trgm") {
            Ok(status) => println!("pg_trgm: {:?}", status),
            Err(error) => {
                eprintln!("Extension status failed: {:?}", error);
                return 1;
            }
        }
    }
    cli::run(&db, &changes, args)
}

const CREATE_ROLE: &str =
    "-- Install only in a new, disposable database. The service owns no tables.
CREATE ROLE dispatch_app LOGIN;";

const GRANTS: &str = "GRANT CONNECT ON DATABASE pack TO dispatch_app;
GRANT USAGE ON SCHEMA public TO dispatch_app;
GRANT SELECT, INSERT (name) ON public.projects TO dispatch_app;
GRANT SELECT, INSERT (project_id, title, priority), UPDATE (status, version) ON public.tickets TO dispatch_app;
GRANT SELECT, INSERT ON public.activity TO dispatch_app;";
