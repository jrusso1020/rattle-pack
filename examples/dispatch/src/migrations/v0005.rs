use super::db::schema::{self, Change, Index, IndexMethod, OperatorClass};
use super::db::{Migration, PostgresSchema};

pub(super) fn migration() -> Result<Migration, schema::SchemaError> {
    // This disposable database owns pg_trgm. Never adopt a shared installation.
    Migration::reversible_schema(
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
    )
}
