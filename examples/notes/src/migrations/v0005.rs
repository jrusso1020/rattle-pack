use super::db::schema::{self, Change, Index};
use super::db::{Migration, PostgresSchema};

pub(super) fn migration() -> Result<Migration, schema::SchemaError> {
    Migration::reversible_schema(
        5,
        "revisions_by_version",
        PostgresSchema,
        &[Change::CreateIndex(
            Index::new("revisions_by_version", "note_revisions")
                .key("version")
                .key("note_id"),
        )],
        &[Change::DropIndex("revisions_by_version")],
    )
}
