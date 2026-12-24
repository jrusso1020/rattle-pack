//! Administrative migration commands for a trusted local application.
//! Drafts and SQL previews use the compiled manifest without database IO.
use super::catalog::{SchemaSnapshot, MAX_BYTES};
use super::Postgres;
use pack_model::database::{Database, TransactionError};
use pack_model::migration::{validate_manifest, MigrationError};
use pack_model::schema::is_identifier;
use pack_model::Migration;
use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

/// The generated index uses the migration name. A column starts nullable
/// and deliberately has no destructive reverse step.
pub enum Template<'a> {
    Empty,
    Index {
        table: &'a str,
        columns: &'a [&'a str],
    },
    AddColumn {
        table: &'a str,
        column: &'a str,
        kind: &'a str,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub enum AuthorError {
    Manifest(MigrationError<()>),
    InvalidIdentifier,
    DuplicateName,
    InvalidIndexKeys,
    UnsupportedColumnType,
    UnknownVersion,
    Irreversible,
}

/// A new, unregistered migration source module. Register the module in
/// `migration_modules!` after reviewing it, then rebuild before generating again.
pub struct Draft {
    module: String,
    source: String,
}

impl Draft {
    /// Render typed source. Only validated identifiers and fixed type names
    /// enter the template. The first module in an empty manifest is v0001.
    pub fn new(
        changes: &[Migration],
        name: &str,
        template: Template<'_>,
    ) -> Result<Self, AuthorError> {
        validate_manifest(changes).map_err(AuthorError::Manifest)?;
        if !is_identifier(name) {
            return Err(AuthorError::InvalidIdentifier);
        }
        if changes.iter().any(|change| change.name == name) {
            return Err(AuthorError::DuplicateName);
        }
        let version = changes.len() + 1;
        let (imports, constructor, body) = match template {
            Template::Empty => (
                "schema",
                "schema",
                String::from("        &[\n            // Add reviewed schema changes here. Empty migrations are rejected.\n        ],")
            ),
            Template::Index { table, columns } => {
                if !is_identifier(table) || !columns.iter().all(|key| is_identifier(key)) {
                    return Err(AuthorError::InvalidIdentifier);
                }
                if columns.is_empty() || columns.len() > 32
                    || columns.iter().enumerate().any(|(i, key)| columns[..i].contains(key))
                {
                    return Err(AuthorError::InvalidIndexKeys);
                }
                let mut keys = String::new();
                for column in columns {
                    keys.push_str(&format!("\n                .key(\"{column}\")"));
                }
                ("schema::{self, Change, Index}", "reversible_schema", format!(
r#"        &[Change::CreateIndex(
            Index::new("{name}", "{table}"){keys},
        )],
        &[Change::DropIndex("{name}")],"#))
            }
            Template::AddColumn { table, column, kind } => {
                if !is_identifier(table) || !is_identifier(column) {
                    return Err(AuthorError::InvalidIdentifier);
                }
                let ty = match kind {
                    "text" => "schema::Text::new()",
                    "bigint" => "schema::BigInt::new()",
                    "boolean" => "schema::Kind::Boolean(None)",
                    "date" => "schema::Kind::Date",
                    "timestamp" => "schema::Kind::Timestamp { default_now: false }",
                    "uuid" => "schema::Uuid::new()",
                    "jsonb" => "schema::Kind::Jsonb",
                    "decimal" => "schema::Kind::Decimal",
                    _ => return Err(AuthorError::UnsupportedColumnType),
                };
                ("schema::{self, Change, Column}", "schema", format!(
r#"        &[Change::AddColumn(
            "{table}",
            Column::new("{column}", {ty}).nullable(),
        )],"#))
            }
        };
        let source = format!(
            r#"use super::db::{imports};
use super::db::{{Migration, PostgresSchema}};

pub(super) fn migration() -> Result<Migration, schema::SchemaError> {{
    Migration::{constructor}(
        {version},
        "{name}",
        PostgresSchema,
{body}
    )
}}
"#
        );
        Ok(Self {
            module: format!("v{version:04}"),
            source,
        })
    }

    pub fn module(&self) -> &str {
        &self.module
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    /// Create one numbered file in an existing trusted directory. Never
    /// overwrite another draft or modify a previously registered module.
    pub fn write_new(&self, directory: &Path) -> io::Result<PathBuf> {
        let path = directory.join(format!("{}.rs", self.module));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        file.write_all(self.source.as_bytes())?;
        Ok(path)
    }
}

/// Inspect one exact script. SQL can contain sensitive literals.
pub fn preview(changes: &[Migration], version: usize, down: bool) -> Result<&str, AuthorError> {
    validate_manifest(changes).map_err(AuthorError::Manifest)?;
    let change = version
        .checked_sub(1)
        .and_then(|i| changes.get(i))
        .ok_or(AuthorError::UnknownVersion)?;
    if down {
        change.down_sql().ok_or(AuthorError::Irreversible)
    } else {
        Ok(change.sql())
    }
}

const USAGE: &str = "Migration commands
  --generate-migration DIR NAME [--index TABLE KEY... | --add-column TABLE COLUMN TYPE]
  --migration-sql VERSION [--down]
  --migration-status | --check-migrations    Check exits 4 when versions are pending.
  --migrate --from VERSION --step COUNT    Require the exact start and a positive count.
  --migrate | --migrate-to VERSION | --revert-to VERSION
  --schema-snapshot | --schema-export
  --schema-check FILE    Use - for stdin. Exit 3 indicates schema drift.

Generation and SQL preview work offline. DIR must exist. Review each draft,
register it in migration_modules! and rebuild before previewing. Column types are
text, bigint, boolean, date, timestamp, uuid, jsonb and decimal.";

fn usage() -> u8 {
    eprintln!("{USAGE}");
    2
}

fn generate(changes: &[Migration], dir: &str, name: &str, args: &[&str]) -> u8 {
    if dir.is_empty() {
        return usage();
    }
    let template = match args {
        [] => Template::Empty,
        ["--index", table, columns @ ..] if !columns.is_empty() => {
            Template::Index { table, columns }
        }
        ["--add-column", table, column, kind] => Template::AddColumn {
            table,
            column,
            kind,
        },
        _ => return usage(),
    };
    let draft = match Draft::new(changes, name, template) {
        Ok(draft) => draft,
        Err(error) => {
            eprintln!("Cannot generate migration: {error:?}");
            return 1;
        }
    };
    match draft.write_new(Path::new(dir)) {
        Ok(path) => {
            println!("Created {}", path.display());
            println!(
                "Review the file, add {} to migration_modules! and rebuild.",
                draft.module()
            );
            0
        }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            eprintln!(
                "{}.rs already exists. Register the pending draft and rebuild.",
                draft.module()
            );
            1
        }
        Err(error) => {
            eprintln!("Cannot write {}.rs: {error}", draft.module());
            1
        }
    }
}

fn read_reviewed(input: impl Read) -> Result<SchemaSnapshot, String> {
    let mut text = String::new();
    input
        .take(MAX_BYTES as u64 + 1)
        .read_to_string(&mut text)
        .map_err(|_| String::from("Could not read schema snapshot."))?;
    let snapshot = SchemaSnapshot::parse(&text)
        .map_err(|error| format!("Invalid schema snapshot: {error:?}"))?;
    if snapshot.schema().name != "public" {
        return Err(String::from("Expected a snapshot of the public schema."));
    }
    Ok(snapshot)
}

fn check_schema(db: &Postgres<'_>, changes: &[Migration], path: &str) -> u8 {
    let reviewed = if path == "-" {
        read_reviewed(io::stdin())
    } else {
        std::fs::File::open(path)
            .map_err(|e| format!("Could not open schema snapshot: {e}"))
            .and_then(read_reviewed)
    };
    let expected = match reviewed {
        Ok(snapshot) => snapshot,
        Err(error) => {
            eprintln!("{error}");
            return 1;
        }
    };
    let actual = match db.schema_snapshot("public", changes) {
        Ok(snapshot) => snapshot,
        Err(error) => {
            eprintln!("Schema snapshot failed: {error:?}");
            return 1;
        }
    };
    let Ok(diff) = expected.diff(&actual) else {
        eprintln!("Cannot compare different schema namespaces.");
        return 1;
    };
    if diff.is_empty() {
        println!("Schema matches version {}.", actual.version());
        return 0;
    }
    if diff.expected_version == diff.actual_version {
        println!("Schema drift at version {}.", diff.actual_version);
    } else {
        println!(
            "Schema drift. Expected version {}, found {}.",
            diff.expected_version, diff.actual_version
        );
    }
    for change in &diff.differences {
        println!("{change}");
    }
    3
}

/// Dispatch a trusted application's administrative arguments, excluding `argv[0]`.
/// Returns 0 on success, 1 on operational errors, 2 on invalid usage, 3 on
/// schema drift and 4 for pending versions with `--check-migrations`.
/// Snapshot output covers the public schema. Export uses the pack-db pipe protocol.
pub fn run(db: &Postgres<'_>, changes: &[Migration], args: &[String]) -> u8 {
    let flags: Vec<_> = args.iter().map(String::as_str).collect();
    let result = match flags.as_slice() {
        ["--help"] => {
            println!("{USAGE}");
            return 0;
        }
        ["--generate-migration", dir, name, rest @ ..] => {
            return generate(changes, dir, name, rest);
        }
        ["--migration-sql", version] | ["--migration-sql", version, "--down"] => {
            let Ok(version) = version.parse() else {
                return usage();
            };
            return match preview(changes, version, flags.len() == 3) {
                Ok(sql) => match io::stdout().write_all(sql.as_bytes()) {
                    Ok(()) => 0,
                    Err(_) => 1,
                },
                Err(error) => {
                    eprintln!("Cannot preview migration: {error:?}");
                    1
                }
            };
        }
        ["--migration-status"] | ["--check-migrations"] => db.migration_status(changes),
        ["--migrate", "--from", from, "--step", count]
        | ["--migrate", "--step", count, "--from", from] => {
            let (Ok(from), Ok(count)) = (from.parse(), count.parse()) else {
                return usage();
            };
            db.migrate_steps(changes, from, count)
        }
        ["--migrate"] => db.migrate(changes),
        [command @ ("--migrate-to" | "--revert-to"), target] => {
            let Ok(version) = target.parse() else {
                return usage();
            };
            if *command == "--revert-to" {
                db.revert_to(changes, version)
            } else {
                db.migrate_to(changes, version)
            }
        }
        ["--schema-export"] => {
            return match db.export_schema(changes) {
                Ok(()) => 0,
                Err(error) => {
                    eprintln!("Schema export failed: {error:?}");
                    1
                }
            };
        }
        ["--schema-check", path] => return check_schema(db, changes, path),
        ["--schema-snapshot"] => {
            return match db.schema_snapshot("public", changes) {
                Ok(snapshot) => {
                    print!("{}", snapshot.as_str());
                    0
                }
                Err(error) => {
                    eprintln!("Schema snapshot failed: {error:?}");
                    1
                }
            };
        }
        _ => return usage(),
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
            if flags == ["--check-migrations"] && !report.pending().is_empty() {
                return 4;
            }
            0
        }
        Err(TransactionError::Operation(MigrationError::UnexpectedVersion {
            expected,
            current,
        })) => {
            eprintln!(
                "Expected schema version {expected}, found {current}. No migrations applied."
            );
            1
        }
        Err(error) => {
            println!("Migration failed: {:?}", error);
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generation_checks_the_compiled_manifest_and_input_before_writing() {
        let previous = Migration::new(1, "initial", "SELECT 1;");
        assert!(Draft::new(std::slice::from_ref(&previous), "initial", Template::Empty).is_err());
        for name in ["", "..", "a/b", "bad-name", "0bad", "a\"b"] {
            assert!(Draft::new(&[], name, Template::Empty).is_err());
        }
        let bad = Migration::new(2, "gap", "SELECT 2;");
        assert!(Draft::new(&[bad], "next", Template::Empty).is_err());
        for columns in [&[][..], &["id", "id"], &["bad.name"], &["id"; 33]] {
            assert!(Draft::new(
                &[],
                "by_id",
                Template::Index {
                    table: "items",
                    columns
                }
            )
            .is_err());
        }
        let draft = Draft::new(
            &[previous],
            "by_id",
            Template::Index {
                table: "items",
                columns: &["owner", "id"],
            },
        )
        .unwrap();
        assert_eq!(draft.module(), "v0002");
        assert!(draft.source().contains("Change::DropIndex(\"by_id\")"));
    }

    #[test]
    fn sql_preview_is_exact_and_never_guesses_a_reverse() {
        let changes = [
            Migration::new(1, "first", "SELECT 1;"),
            Migration::new(2, "next", "SELECT 2;\n").with_down("SELECT 3;"),
        ];
        assert_eq!(preview(&changes, 2, false).unwrap(), "SELECT 2;\n");
        assert_eq!(preview(&changes, 2, true).unwrap(), "SELECT 3;");
        assert!(preview(&changes, 1, true).is_err());
        assert!(preview(&changes, 0, false).is_err());
        assert!(preview(&changes, 3, false).is_err());
    }
}
