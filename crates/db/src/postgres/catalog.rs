//! Read PostgreSQL 16 table metadata without executing table queries.
//! Definitions and defaults may contain sensitive literals. Review snapshots
//! before sharing them. They are structural comparisons, not executable SQL.
use super::{Error, Isolation, PgTransaction, Postgres, TransactionIsolation};
use pack_model::database::TransactionError;
use pack_model::migration::{MigrationError, MigrationSession};
use pack_model::{BindValue, FieldCode, Jsonb, Migration, Row};
use pack_pg_wire::MAX_ROWS;
use std::ops::ControlFlow;

mod drift;
pub use drift::{Difference, Drift, Object, SchemaDiff, SnapshotError};

#[derive(Debug, PartialEq, Eq)]
pub enum CatalogError {
    InvalidNamespace,
    MissingSchema,
    PermissionDenied,
    InvalidMetadata,
    TooLarge,
    History(Box<MigrationError<Error>>),
    Adapter(Box<Error>),
}

pub type CatalogResult<T> = Result<T, TransactionError<CatalogError, Error>>;

#[derive(PartialEq, Eq)]
pub struct SchemaInfo {
    pub name: String,
    pub tables: Vec<TableInfo>,
}

#[derive(PartialEq, Eq)]
pub struct TableInfo {
    pub name: String,
    pub partitioned: bool,
    /// Live user columns in physical order, skipping dropped attributes.
    pub columns: Vec<ColumnInfo>,
    pub constraints: Vec<ConstraintInfo>,
    /// Includes indexes that back constraints.
    pub indexes: Vec<IndexInfo>,
}

#[derive(PartialEq, Eq)]
pub struct ColumnInfo {
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
    pub generation: Generation,
}

#[derive(PartialEq, Eq)]
pub enum Generation {
    Plain,
    Default(String),
    IdentityAlways,
    IdentityByDefault,
    Stored(String),
}

#[derive(PartialEq, Eq)]
pub struct ConstraintInfo {
    pub name: String,
    pub kind: ConstraintType,
    pub definition: String,
    pub validated: bool,
    pub deferrable: bool,
    pub initially_deferred: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ConstraintType {
    PrimaryKey,
    ForeignKey,
    Unique,
    Check,
    Exclusion,
    Trigger,
}

#[derive(PartialEq, Eq)]
pub struct IndexInfo {
    pub name: String,
    pub definition: String,
    pub unique: bool,
    pub primary: bool,
    pub valid: bool,
}

/// A checked migration version and the live table metadata observed while
/// holding the migration lock. Keep the manifest and snapshot together.
pub struct SchemaSnapshot {
    version: usize,
    schema: SchemaInfo,
    lines: String,
}

impl SchemaSnapshot {
    pub fn version(&self) -> usize {
        self.version
    }

    pub fn schema(&self) -> &SchemaInfo {
        &self.schema
    }

    /// JSON Lines with a format version, namespace and migration version in
    /// the header. Each subsequent line identifies one catalog object.
    pub fn as_str(&self) -> &str {
        &self.lines
    }
}

impl SchemaInfo {
    pub fn table(&self, name: &str) -> Option<&TableInfo> {
        self.tables.iter().find(|t| t.name == name)
    }

    fn push(&mut self, item: &Jsonb) -> Result<(), CatalogError> {
        use CatalogError::InvalidMetadata;
        let text = |key| item.get(key).and_then(Jsonb::as_str).ok_or(InvalidMetadata);
        let flag = |key| {
            item.get(key)
                .and_then(Jsonb::as_bool)
                .ok_or(InvalidMetadata)
        };
        let name = text("table")?;
        if item.get("partitioned").is_some() {
            if self.tables.last().is_some_and(|t| t.name.as_str() >= name) {
                return Err(InvalidMetadata);
            }
            self.tables.push(TableInfo {
                name: name.to_owned(),
                partitioned: flag("partitioned")?,
                columns: Vec::new(),
                constraints: Vec::new(),
                indexes: Vec::new(),
            });
            return Ok(());
        }
        let table = self
            .tables
            .last_mut()
            .filter(|t| t.name == name)
            .ok_or(InvalidMetadata)?;
        if item.get("column").is_some() {
            let expression = item.get("expression").ok_or(InvalidMetadata)?;
            let generation = match (text("generation")?, expression.is_null()) {
                ("plain", true) => Generation::Plain,
                ("default", false) => Generation::Default(text("expression")?.to_owned()),
                ("identity_always", true) => Generation::IdentityAlways,
                ("identity_by_default", true) => Generation::IdentityByDefault,
                ("stored", false) => Generation::Stored(text("expression")?.to_owned()),
                _ => return Err(InvalidMetadata),
            };
            table.columns.push(ColumnInfo {
                name: text("column")?.to_owned(),
                data_type: text("type")?.to_owned(),
                nullable: flag("nullable")?,
                generation,
            });
        } else if item.get("constraint").is_some() {
            let kind = match text("kind")? {
                "primary_key" => ConstraintType::PrimaryKey,
                "foreign_key" => ConstraintType::ForeignKey,
                "unique" => ConstraintType::Unique,
                "check" => ConstraintType::Check,
                "exclusion" => ConstraintType::Exclusion,
                "trigger" => ConstraintType::Trigger,
                _ => return Err(InvalidMetadata),
            };
            table.constraints.push(ConstraintInfo {
                name: text("constraint")?.to_owned(),
                kind,
                definition: text("definition")?.to_owned(),
                validated: flag("validated")?,
                deferrable: flag("deferrable")?,
                initially_deferred: flag("initially_deferred")?,
            });
        } else {
            table.indexes.push(IndexInfo {
                name: text("index")?.to_owned(),
                definition: text("definition")?.to_owned(),
                unique: flag("unique")?,
                primary: flag("primary")?,
                valid: flag("valid")?,
            });
        }
        Ok(())
    }
}

// Each table header precedes its children. The outer join retains the schema
// even when it has no tables. Never select user rows or include object IDs.
const CATALOG: &str = r#"SELECT has_schema_privilege(n.oid, 'USAGE') AND
       (t.oid IS NULL OR has_table_privilege(t.oid, 'SELECT')), m.item
FROM pg_catalog.pg_namespace n
LEFT JOIN pg_catalog.pg_class t ON t.relnamespace = n.oid
    AND t.relkind IN ('r', 'p')
    AND NOT (n.nspname = 'public' AND t.relname = 'pack_migrations')
LEFT JOIN LATERAL (
    SELECT 0 AS section, 0 AS pos, ''::text AS label,
           jsonb_build_object('table', t.relname, 'partitioned', t.relkind = 'p') AS item
    WHERE t.oid IS NOT NULL
    UNION ALL
    SELECT 1, a.attnum, '', jsonb_build_object(
        'table', t.relname, 'column', a.attname, 'type', format_type(a.atttypid, a.atttypmod),
        'nullable', NOT a.attnotnull, 'generation', CASE
            WHEN a.attidentity = 'a' THEN 'identity_always'
            WHEN a.attidentity = 'd' THEN 'identity_by_default'
            WHEN a.attgenerated = 's' THEN 'stored'
            WHEN a.attidentity <> '' OR a.attgenerated <> '' THEN NULL
            WHEN a.atthasdef THEN 'default' ELSE 'plain' END,
        'expression', pg_get_expr(d.adbin, d.adrelid))
    FROM pg_catalog.pg_attribute a
    LEFT JOIN pg_catalog.pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum
    WHERE a.attrelid = t.oid AND a.attnum > 0 AND NOT a.attisdropped
    UNION ALL
    SELECT 2, 0, c.conname::text, jsonb_build_object(
        'table', t.relname, 'constraint', c.conname, 'kind', CASE c.contype
            WHEN 'p' THEN 'primary_key' WHEN 'f' THEN 'foreign_key' WHEN 'u' THEN 'unique'
            WHEN 'c' THEN 'check' WHEN 'x' THEN 'exclusion' WHEN 't' THEN 'trigger' END,
        'validated', c.convalidated, 'deferrable', c.condeferrable,
        'initially_deferred', c.condeferred, 'definition',
        -- Re-parsing pg_dump SQL can flatten nested AND terms in CHECKs.
        pg_get_constraintdef(c.oid, c.contype = 'c'))
    FROM pg_catalog.pg_constraint c WHERE c.conrelid = t.oid
    UNION ALL
    SELECT 3, 0, i.relname::text, jsonb_build_object(
        'table', t.relname, 'index', i.relname, 'unique', x.indisunique,
        'primary', x.indisprimary, 'valid', x.indisvalid, 'definition', pg_get_indexdef(i.oid))
    FROM pg_catalog.pg_index x JOIN pg_catalog.pg_class i ON i.oid = x.indexrelid
    WHERE x.indrelid = t.oid
) m ON true
WHERE n.nspname::text = $1
ORDER BY t.relname::text COLLATE "C", m.section, m.pos, m.label COLLATE "C" LIMIT $2"#;

const MAX_OBJECTS: usize = 8192;
pub(super) const MAX_BYTES: usize = 1024 * 1024;

/// Extension control files belong to the server. Installation is per database.
#[derive(Debug, PartialEq, Eq)]
pub enum ExtensionStatus {
    Unavailable,
    Available {
        default_version: Option<String>,
    },
    Installed {
        schema: String,
        version: String,
        default_version: Option<String>,
    },
}

/// One version supplied by the server's extension files.
#[derive(Debug, PartialEq, Eq)]
pub struct ExtensionVersion {
    pub version: String,
    pub installed: bool,
}

fn check_extension_name(name: &str) -> Result<(), Error> {
    if name.is_empty() || name.len() > 63 || name.as_bytes().contains(&0) {
        return Err(Error::InvalidInput);
    }
    Ok(())
}

impl Postgres<'_> {
    /// List server-supplied versions in byte order, independent of upgrade paths.
    /// Unavailable extensions return an empty list. More than 64 versions
    /// return an error instead of a partial list.
    pub fn extension_versions(&self, name: &str) -> Result<Vec<ExtensionVersion>, Error> {
        check_extension_name(name)?;
        let rows = self.0.query_many(
            r#"SELECT version, installed FROM pg_catalog.pg_available_extension_versions
               WHERE name::text = $1 ORDER BY version COLLATE "C""#,
            &[name.as_bytes()],
            MAX_ROWS,
        )?;
        rows.into_iter()
            .map(|fields| {
                let row = Row::new(&fields, 2).map_err(|_| Error::Protocol)?;
                let bytes = row.required(0).map_err(|_| Error::Protocol)?;
                Ok(ExtensionVersion {
                    version: std::str::from_utf8(bytes)
                        .map_err(|_| Error::Protocol)?
                        .to_owned(),
                    installed: row.boolean(1).map_err(|_| Error::Protocol)?,
                })
            })
            .collect()
    }

    /// Inspect one extension without installing or changing it. An installed
    /// extension can outlive its server files, so its default version may be absent.
    pub fn extension_status(&self, name: &str) -> Result<ExtensionStatus, Error> {
        check_extension_name(name)?;
        let Some(fields) = self.0.query_one(
            "SELECT a.default_version, e.extversion, n.nspname
             FROM pg_catalog.pg_available_extensions a
             FULL JOIN pg_catalog.pg_extension e ON a.name = e.extname
             LEFT JOIN pg_catalog.pg_namespace n ON n.oid = e.extnamespace
             WHERE COALESCE(a.name, e.extname)::text = $1",
            &[name.as_bytes()],
        )?
        else {
            return Ok(ExtensionStatus::Unavailable);
        };
        let row = Row::new(&fields, 3).map_err(|_| Error::Protocol)?;
        let text = |i| {
            row.optional(i)
                .map_err(|_| Error::Protocol)?
                .map(|bytes| std::str::from_utf8(bytes).map(str::to_owned))
                .transpose()
                .map_err(|_| Error::Protocol)
        };
        let default_version = text(0)?;
        match (text(1)?, text(2)?) {
            (Some(version), Some(schema)) => Ok(ExtensionStatus::Installed {
                schema,
                version,
                default_version,
            }),
            (None, None) => Ok(ExtensionStatus::Available { default_version }),
            _ => Err(Error::Protocol),
        }
    }

    /// Inspect ordinary and partitioned tables, including untracked databases.
    pub fn inspect_schema(&self, namespace: &str) -> CatalogResult<SchemaInfo> {
        self.transaction_at(Isolation::ReadCommitted, |tx| {
            configure(tx, namespace)?;
            read(tx, namespace, None)
        })
    }

    /// Check the entire installed manifest and capture schema metadata on
    /// the same connection. A missing ledger counts as version zero.
    pub fn schema_snapshot(
        &self,
        namespace: &str,
        changes: &[Migration],
    ) -> CatalogResult<SchemaSnapshot> {
        // At READ COMMITTED the history read gets a fresh snapshot after any
        // previous installer releases the advisory lock.
        self.transaction_at(Isolation::ReadCommitted, |tx| {
            configure(tx, namespace)?;
            let version = tx
                .migration_version(changes)
                .map_err(|e| CatalogError::History(Box::new(e)))?;
            let header = Jsonb::object([
                ("format", Jsonb::integer(1)),
                (
                    "schema",
                    Jsonb::string(namespace).map_err(|_| CatalogError::InvalidNamespace)?,
                ),
                ("version", Jsonb::integer(version as i64)),
            ])
            .map_err(|_| CatalogError::InvalidMetadata)?;
            let mut bytes = header.to_bind_bytes();
            bytes.push(b'\n');
            let schema = read(tx, namespace, Some(&mut bytes))?;
            let lines = String::from_utf8(bytes).map_err(|_| CatalogError::InvalidMetadata)?;
            Ok(SchemaSnapshot {
                version,
                schema,
                lines,
            })
        })
    }
}

fn configure(tx: &mut PgTransaction, namespace: &str) -> Result<(), CatalogError> {
    if namespace.is_empty() || namespace.len() > 63 || namespace.as_bytes().contains(&0) {
        return Err(CatalogError::InvalidNamespace);
    }
    // Deparsing otherwise depends on which relations are visible to this role.
    tx.0.query_one(
        "SELECT pg_catalog.set_config('search_path', 'pg_catalog', true),
        pg_catalog.set_config('TimeZone', 'UTC', true),
        pg_catalog.set_config('DateStyle', 'ISO, YMD', true),
        pg_catalog.set_config('quote_all_identifiers', 'off', true)",
        &[],
    )
    .map_err(|e| CatalogError::Adapter(Box::new(e)))?
    .ok_or(CatalogError::InvalidMetadata)?;
    Ok(())
}

fn read(
    tx: &mut PgTransaction,
    namespace: &str,
    mut output: Option<&mut Vec<u8>>,
) -> Result<SchemaInfo, CatalogError> {
    use CatalogError::{Adapter, InvalidMetadata, TooLarge};
    let mut info = SchemaInfo {
        name: namespace.to_owned(),
        tables: Vec::new(),
    };
    let mut seen = false;
    let mut count = 0;
    let mut size = output.as_ref().map_or(0, |buf| buf.len());
    let mut accept = |fields: &[Option<Vec<u8>>]| {
        let row = Row::new(fields, 2).map_err(|_| InvalidMetadata)?;
        if !row.boolean(0).map_err(|_| InvalidMetadata)? {
            return Err(CatalogError::PermissionDenied);
        }
        seen = true;
        if let Some(raw) = row.optional(1).map_err(|_| InvalidMetadata)? {
            count += 1;
            if count > MAX_OBJECTS {
                return Err(TooLarge);
            }
            let item = Jsonb::parse(raw).map_err(|e| match e {
                FieldCode::TooLong => TooLarge,
                _ => InvalidMetadata,
            })?;
            let line = item.to_bind_bytes();
            size += line.len() + 1;
            if size > MAX_BYTES {
                return Err(TooLarge);
            }
            info.push(&item)?;
            if let Some(buf) = &mut output {
                buf.extend_from_slice(&line);
                buf.push(b'\n');
            }
        }
        Ok(())
    };
    let result =
        tx.0.stream_select(
            CATALOG,
            &[
                namespace.as_bytes(),
                (MAX_OBJECTS + 1).to_string().as_bytes(),
            ],
            MAX_ROWS,
            |row| match accept(&row) {
                Ok(()) => ControlFlow::Continue(()),
                Err(e) => ControlFlow::Break(e),
            },
        )
        .map_err(|e| Adapter(Box::new(e)))?;
    if let ControlFlow::Break(error) = result {
        return Err(error);
    }
    if !seen {
        return Err(CatalogError::MissingSchema);
    }
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_items_fail_without_exposing_catalog_text() {
        let mut info = SchemaInfo {
            name: "public".to_string(),
            tables: vec![],
        };
        let header = Jsonb::parse(br#"{"table":"orders","partitioned":false}"#).unwrap();
        info.push(&header).unwrap();
        for raw in [
            r#"{"table":"orders","index":"idx","definition":"private literal"}"#,
            r#"{"table":"other","column":"id","type":"integer","nullable":false,"generation":"plain","expression":null}"#,
            r#"{"table":"orders","column":"id","type":"integer","nullable":false,"generation":"stored","expression":null}"#,
            r#"{"table":"orders","constraint":"future","kind":"?"}"#,
        ] {
            let result = info.push(&Jsonb::parse(raw.as_bytes()).unwrap());
            assert_eq!(result, Err(CatalogError::InvalidMetadata));
        }
        assert_eq!(info.tables.len(), 1);
        assert!(info.tables[0].columns.is_empty());
    }
}
