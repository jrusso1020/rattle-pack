//! Explicit administrative command for the disposable sandbox only.
use pack_db::schema::{BigInt, Change, Column, Kind, SchemaError, Table, Text, Uuid};
use pack_db::{Database, Migration, Postgres, PostgresSchema};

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
    let revision = Table::new("note_revisions")
        .add("note_id", BigInt::new().references("notes", "id"))
        .add("version", BigInt::new().positive())
        .add("body", Text::new().printable(256))
        .primary_key(&["note_id", "version"]);
    let history = Migration::schema(
        3,
        "003_revisions.sql",
        PostgresSchema,
        &[
            Change::AddColumn(
                "notes",
                Column::new("version", BigInt::new().positive().default_value(1)),
            ),
            Change::CreateTable(revision),
            Change::Sql(
                "INSERT INTO public.note_revisions (note_id, version, body)
SELECT id, version, body FROM public.notes;
GRANT UPDATE (body, version) ON public.notes TO pack_app;
GRANT SELECT, INSERT ON public.note_revisions TO pack_app;",
            ),
        ],
    )?;
    let identifiers = Migration::schema(
        4,
        "004_public_id.sql",
        PostgresSchema,
        &[Change::AddColumn(
            "notes",
            Column::new("public_id", Uuid::new().generated()).unique(),
        )],
    )?;
    let lookup = Migration::reversible_schema(
        5,
        "revisions_by_version",
        PostgresSchema,
        &[Change::Index {
            name: "revisions_by_version",
            table: "note_revisions",
            columns: &["version", "note_id"],
            unique: false,
            predicate: None,
        }],
        &[Change::DropIndex("revisions_by_version")],
    )?;
    Ok(vec![create, date, history, identifiers, lookup])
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
        Mode::Status => db.migration_status(&changes),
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

const CREATE_ROLE: &str = "-- Apply to an empty, disposable database named pack.
CREATE ROLE pack_app LOGIN;";

const GRANTS: &str = "GRANT CONNECT ON DATABASE pack TO pack_app;
GRANT USAGE ON SCHEMA public TO pack_app;
GRANT SELECT, INSERT (body) ON public.notes TO pack_app;";
