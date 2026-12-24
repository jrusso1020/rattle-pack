//! PostgreSQL DDL for explicitly qualified tables. Formatting is part of migration history.
use pack_model::schema::{
    identifier, AlterColumn, ArrayType, Change, CheckExpr, Column, ColumnType, Compare,
    DefaultValue, Deferrable, Exclude, Exclusion, ExclusionMethod, ForeignKey, ForeignKeyAction,
    Index, IndexKey, IndexMethod, IndexPredicate, IndexTerm, Kind, OperatorClass, RangeType,
    Schema, SchemaDialect, SchemaError,
};

use super::{migration::MIGRATION_LOCK, Error, Postgres};
use pack_model::Order;
use std::time::Duration;

/// Render validated schema declarations offline for the PostgreSQL adapter.
pub struct PostgresSchema;

// Double quotes within the SQL literal are ordinary characters. Double
// apostrophes and explicitly escape backslashes independent of session settings.
fn literal(value: &str) -> String {
    let quoted = value.replace('\'', "''");
    if quoted.contains('\\') {
        format!("E'{}'", quoted.replace('\\', "\\\\"))
    } else {
        format!("'{quoted}'")
    }
}

fn storage(kind: ColumnType) -> String {
    match kind {
        ColumnType::Array(element) => match element {
            ArrayType::Text => "text[]",
            ArrayType::Jsonb => "jsonb[]",
            ArrayType::BigInt => "bigint[]",
            ArrayType::Boolean => "boolean[]",
            ArrayType::Decimal => "numeric[]",
            ArrayType::Uuid => "uuid[]",
            ArrayType::Binary => "bytea[]",
            ArrayType::Date => "date[]",
            ArrayType::Time => "time without time zone[]",
            ArrayType::LocalTimestamp => "timestamp without time zone[]",
            ArrayType::Timestamp => "timestamptz[]",
        },
        ColumnType::Text => "text",
        ColumnType::Range(element) => match element {
            RangeType::Integer => "int4range",
            RangeType::BigInt => "int8range",
            RangeType::Decimal => "numrange",
            RangeType::Date => "daterange",
            RangeType::LocalTimestamp => "tsrange",
            RangeType::Timestamp => "tstzrange",
        },
        ColumnType::Jsonb => "jsonb",
        ColumnType::Binary => "bytea",
        ColumnType::BigInt => "bigint",
        ColumnType::Boolean => "boolean",
        ColumnType::Decimal => "numeric",
        ColumnType::FixedDecimal { precision, scale } => {
            return format!("numeric({precision}, {scale})")
        }
        ColumnType::Date => "date",
        ColumnType::Time => "time without time zone",
        ColumnType::LocalTimestamp => "timestamp without time zone",
        ColumnType::Timestamp => "timestamptz",
        ColumnType::Uuid => "uuid",
    }
    .to_owned()
}

fn default_sql(value: DefaultValue) -> String {
    match value {
        DefaultValue::Text(text) => literal(text),
        DefaultValue::Decimal(number) => format!("{}::numeric", literal(number)),
        DefaultValue::BigInt(n) => n.to_string(),
        DefaultValue::Boolean(true) => "TRUE".into(),
        DefaultValue::Boolean(false) => "FALSE".into(),
        DefaultValue::CurrentTimestamp => "CURRENT_TIMESTAMP".into(),
        DefaultValue::StatementTimestamp => "statement_timestamp()".into(),
        DefaultValue::RandomUuid => "gen_random_uuid()".into(),
        DefaultValue::Jsonb(text) => format!("{}::jsonb", literal(text)),
        DefaultValue::EmptyArray(element) => {
            format!("ARRAY[]::{}", storage(ColumnType::Array(element)))
        }
        DefaultValue::TextArray(values) => {
            let items = values.iter().map(|s| literal(s)).collect::<Vec<_>>();
            format!("ARRAY[{}]::text[]", items.join(", "))
        }
        DefaultValue::BigIntArray(values) => {
            let items = values.iter().map(i64::to_string).collect::<Vec<_>>();
            format!("ARRAY[{}]::bigint[]", items.join(", "))
        }
    }
}

fn alteration(action: AlterColumn) -> String {
    match action {
        AlterColumn::SetNotNull => "SET NOT NULL".into(),
        AlterColumn::DropNotNull => "DROP NOT NULL".into(),
        AlterColumn::DropDefault => "DROP DEFAULT".into(),
        AlterColumn::Type(ty) => format!("TYPE {}", storage(ty)),
        AlterColumn::SetDefault(value) => format!("SET DEFAULT {}", default_sql(value)),
    }
}

fn column(namespace: &str, c: &Column) -> String {
    let name = c.name;
    if matches!(c.kind, Kind::Identity) {
        return format!(
            "{name} bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY CHECK ({name} > 0)"
        );
    }
    let mut sql = format!("{name} {}", storage(c.kind.column_type()));
    if !c.nullable {
        sql.push_str(" NOT NULL");
    }
    if c.unique {
        sql.push_str(" UNIQUE");
    }
    if let Some(value) = c.default {
        sql.push_str(" DEFAULT ");
        sql.push_str(&default_sql(value));
    }
    match c.kind {
        Kind::Binary(max) => sql.push_str(&format!(" CHECK (octet_length({name}) <= {max})")),
        Kind::Text(text) => {
            if let Some(value) = text.default {
                sql.push_str(&format!(" DEFAULT {}", literal(value)));
            }
            if let Some(max) = text.printable_bytes {
                sql.push_str(&format!(
                    " CHECK (
        octet_length({name}) BETWEEN 1 AND {max} AND
        {name} COLLATE \"C\" !~ '[^ -~]' AND btrim({name}) <> ''
    )"
                ));
            }
            if let Some(values) = text.choices {
                let choices: Vec<String> = values.iter().map(|v| literal(v)).collect();
                sql.push_str(&format!(" CHECK ({name} IN ({}))", choices.join(",")));
            }
        }
        Kind::BigInt(number) => {
            if let Some(value) = number.default {
                sql.push_str(&format!(" DEFAULT {value}"));
            }
            if let Some((table, key)) = number.reference {
                sql.push_str(&format!(" REFERENCES {namespace}.{table}({key})"));
            }
            if number.positive {
                sql.push_str(&format!(" CHECK ({name} > 0)"));
            }
        }
        // PostgreSQL allows NaN even in a column with a fixed precision.
        Kind::FixedDecimal { .. } => sql.push_str(&format!(" CHECK ({name} <> 'NaN'::numeric)")),
        Kind::Boolean(Some(value)) => sql.push_str(if value {
            " DEFAULT TRUE"
        } else {
            " DEFAULT FALSE"
        }),
        Kind::Uuid(value) => {
            if value.default_random {
                sql.push_str(" DEFAULT gen_random_uuid()");
            }
            if let Some((table, key)) = value.reference {
                sql.push_str(&format!(" REFERENCES {namespace}.{table}({key})"));
            }
        }
        Kind::StatementTimestamp => sql.push_str(" DEFAULT statement_timestamp()"),
        Kind::Timestamp { default_now: true } => sql.push_str(" DEFAULT CURRENT_TIMESTAMP"),
        _ => {}
    }
    sql
}

fn timing(value: Deferrable) -> &'static str {
    match value {
        Deferrable::NotDeferrable => "",
        Deferrable::InitiallyImmediate => " DEFERRABLE INITIALLY IMMEDIATE",
        Deferrable::InitiallyDeferred => " DEFERRABLE INITIALLY DEFERRED",
    }
}

fn predicate_sql(test: IndexPredicate) -> String {
    match test {
        IndexPredicate::IsNull(field) => format!("{field} IS NULL"),
        IndexPredicate::IsNotNull(field) => format!("{field} IS NOT NULL"),
    }
}

fn check_sql(expr: CheckExpr) -> String {
    let op = |compare| match compare {
        Compare::Eq => "=",
        Compare::Ne => "<>",
        Compare::Lt => "<",
        Compare::Le => "<=",
        Compare::Gt => ">",
        Compare::Ge => ">=",
    };
    match expr {
        CheckExpr::Columns(a, cmp, b) => format!("{a} {} {b}", op(cmp)),
        CheckExpr::Integer(a, cmp, n) => format!("{a} {} {n}", op(cmp)),
        CheckExpr::Text(a, cmp, value) => format!("{a} {} {}", op(cmp), literal(value)),
        CheckExpr::NonEmptyRange(name) => format!("NOT isempty({name})"),
        CheckExpr::IsNotNull(name) => format!("{name} IS NOT NULL"),
    }
}

fn exclusion_sql(rule: &Exclusion) -> String {
    let method = match rule.method {
        ExclusionMethod::BTree => "btree",
        ExclusionMethod::Gist => "gist",
    };
    let keys: Vec<_> = rule
        .keys
        .iter()
        .map(|k| match k {
            Exclude::Equal(col) => format!("{col} WITH ="),
            Exclude::Overlaps(col) => format!("{col} WITH &&"),
        })
        .collect();
    let mut sql = format!("EXCLUDE USING {method} ({})", keys.join(", "));
    if let Some(test) = rule.predicate {
        sql.push_str(&format!(" WHERE ({})", predicate_sql(test)));
    }
    sql.push_str(timing(rule.deferrable));
    sql
}

fn foreign_key_sql(namespace: &str, fk: &ForeignKey) -> String {
    let (local, remote): (Vec<_>, Vec<_>) = fk.columns.iter().copied().unzip();
    let mut sql = format!(
        "ALTER TABLE {namespace}.{} ADD CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {namespace}.{} ({})",
        fk.table, fk.name, local.join(", "), fk.parent, remote.join(", ")
    );
    if fk.match_full {
        sql.push_str(" MATCH FULL");
    }
    for (event, action) in [(" ON DELETE ", fk.on_delete), (" ON UPDATE ", fk.on_update)] {
        let clause = match action {
            ForeignKeyAction::NoAction => continue,
            ForeignKeyAction::Restrict => "RESTRICT",
            ForeignKeyAction::Cascade => "CASCADE",
            ForeignKeyAction::SetNull => "SET NULL",
            ForeignKeyAction::SetDefault => "SET DEFAULT",
        };
        sql.push_str(event);
        sql.push_str(clause);
    }
    sql.push_str(timing(fk.deferrable));
    if fk.not_valid {
        sql.push_str(" NOT VALID");
    }
    sql.push_str(";\n");
    sql
}

fn index_sql(namespace: &str, index: &Index, concurrent: bool) -> String {
    let mode = if concurrent { "CONCURRENTLY " } else { "" };
    let prefix = if index.unique { "UNIQUE " } else { "" };
    let method = match index.method {
        // Preserve the exact text of existing B-tree migrations.
        IndexMethod::BTree => "",
        IndexMethod::Hash => " USING hash",
        IndexMethod::Gin => " USING gin",
        IndexMethod::Gist => " USING gist",
        IndexMethod::SpGist => " USING spgist",
        IndexMethod::Brin => " USING brin",
    };
    let mut sql = format!(
        "CREATE {prefix}INDEX {mode}{} ON {namespace}.{}{method} (",
        index.name, index.table
    );
    for (i, term) in index.keys.iter().enumerate() {
        if i > 0 {
            sql.push_str(", ");
        }
        match term.key {
            IndexKey::Column(name) => sql.push_str(name),
            IndexKey::Lower(name) => sql.push_str(&format!(r#"lower({name} COLLATE "C")"#)),
        }
        if let Some(class) = term.opclass {
            let (schema, name) = match class {
                OperatorClass::TextPattern => ("pg_catalog", "text_pattern_ops"),
                OperatorClass::JsonbPath => ("pg_catalog", "jsonb_path_ops"),
                OperatorClass::GinTrgm(schema) => (schema, "gin_trgm_ops"),
                OperatorClass::GistTrgm(schema) => (schema, "gist_trgm_ops"),
                OperatorClass::Named { schema, name } => (schema, name),
            };
            sql.push_str(&format!(r#" "{schema}"."{name}""#));
        }
        if let Some(order) = term.order {
            sql.push_str(match order {
                Order::Asc => " ASC",
                Order::Desc => " DESC",
                Order::AscNullsFirst => " ASC NULLS FIRST",
                Order::AscNullsLast => " ASC NULLS LAST",
                Order::DescNullsFirst => " DESC NULLS FIRST",
                Order::DescNullsLast => " DESC NULLS LAST",
            });
        }
    }
    sql.push(')');
    if !index.include.is_empty() {
        sql.push_str(&format!(" INCLUDE ({})", index.include.join(", ")));
    }
    if index.nulls_not_distinct {
        sql.push_str(" NULLS NOT DISTINCT");
    }
    if let Some(test) = index.predicate {
        sql.push_str(&format!(" WHERE {}", predicate_sql(test)));
    }
    if !concurrent {
        sql.push_str(";\n");
    }
    sql
}

/// A rejected concurrent build can still leave an invalid PostgreSQL index.
/// Inspect the catalog before deciding whether to remove or rebuild it.
#[derive(Debug, PartialEq, Eq)]
pub enum ConcurrentIndexError {
    Schema(SchemaError),
    Driver(Error),
}

fn concurrent_sql(namespace: &'static str, index: &Index) -> Result<String, SchemaError> {
    identifier(namespace)?;
    index.validate()?;
    Ok(index_sql(&format!(r#""{namespace}""#), index, true))
}

impl Postgres<'_> {
    /// Build a reviewed index outside the migration ledger. The timeout
    /// applies separately to acquiring the migration lock and building the index.
    /// A duplicate name is an error even if the existing index is invalid.
    pub fn create_index_concurrently(
        &self,
        namespace: &'static str,
        index: &Index,
        timeout: Duration,
    ) -> Result<(), ConcurrentIndexError> {
        let sql = concurrent_sql(namespace, index).map_err(ConcurrentIndexError::Schema)?;
        self.0
            .concurrent_index(&sql, MIGRATION_LOCK, timeout)
            .map_err(ConcurrentIndexError::Driver)
    }

    /// Remove one reviewed index by schema and name, without CASCADE.
    /// Verify its identity and dependencies before calling this operation.
    pub fn drop_index_concurrently(
        &self,
        namespace: &'static str,
        name: &'static str,
        timeout: Duration,
    ) -> Result<(), ConcurrentIndexError> {
        identifier(namespace).map_err(ConcurrentIndexError::Schema)?;
        identifier(name).map_err(ConcurrentIndexError::Schema)?;
        let sql = format!(r#"DROP INDEX CONCURRENTLY "{namespace}"."{name}" RESTRICT"#);
        self.0
            .concurrent_index(&sql, MIGRATION_LOCK, timeout)
            .map_err(ConcurrentIndexError::Driver)
    }
}

struct InSchema(&'static str);

impl PostgresSchema {
    /// Compile one version for a named schema. Typed references use the same
    /// namespace. Trusted SQL fragments and the shared ledger are unchanged.
    pub fn in_schema(name: &'static str) -> impl SchemaDialect {
        InSchema(name)
    }
}

impl SchemaDialect for PostgresSchema {
    fn render(&self, schema: &Schema) -> Result<String, SchemaError> {
        InSchema("public").render(schema)
    }
}

impl SchemaDialect for InSchema {
    fn render(&self, schema: &Schema) -> Result<String, SchemaError> {
        identifier(self.0)?;
        // Existing migration history compares every byte, including quotation.
        let namespace = if self.0 == "public" {
            String::from("public")
        } else {
            format!(r#""{}""#, self.0)
        };
        let mut sql = String::new();
        for change in schema.changes() {
            match change {
                Change::CreateTable(table) => {
                    let mut lines: Vec<String> = table
                        .columns
                        .iter()
                        .map(|c| column(&namespace, c))
                        .collect();
                    if let Some(key) = table.primary_key {
                        lines.push(format!("PRIMARY KEY ({})", key.join(", ")));
                    }
                    sql.push_str(&format!(
                        "CREATE TABLE {namespace}.{} (\n    {}\n);\n",
                        table.name,
                        lines.join(",\n    ")
                    ));
                }
                Change::AddCheck(rule) => sql.push_str(&format!(
                    "ALTER TABLE {namespace}.{} ADD CONSTRAINT {} CHECK ({}){};\n",
                    rule.table,
                    rule.name,
                    check_sql(rule.expression),
                    if rule.not_valid { " NOT VALID" } else { "" }
                )),
                Change::AddUnique(rule) => sql.push_str(&format!(
                    "ALTER TABLE {namespace}.{} ADD CONSTRAINT {} UNIQUE{} ({}){};\n",
                    rule.table,
                    rule.name,
                    if rule.nulls_not_distinct {
                        " NULLS NOT DISTINCT"
                    } else {
                        ""
                    },
                    rule.columns.join(", "),
                    timing(rule.deferrable)
                )),
                Change::AddExclusion(rule) => sql.push_str(&format!(
                    "ALTER TABLE {namespace}.{} ADD CONSTRAINT {} {};\n",
                    rule.table,
                    rule.name,
                    exclusion_sql(rule)
                )),
                Change::AddForeignKey(fk) => sql.push_str(&foreign_key_sql(&namespace, fk)),
                Change::ValidateConstraint(table, name) => sql.push_str(&format!(
                    "ALTER TABLE {namespace}.{table} VALIDATE CONSTRAINT {name};\n"
                )),
                Change::DropConstraint(table, name) => sql.push_str(&format!(
                    "ALTER TABLE {namespace}.{table} DROP CONSTRAINT {name} RESTRICT;\n"
                )),
                Change::AddColumn(table, c) => {
                    sql.push_str(&format!(
                        "ALTER TABLE {namespace}.{table} ADD COLUMN {};\n",
                        column(&namespace, c)
                    ));
                }
                Change::RenameTable { from, to } => {
                    sql.push_str(&format!("ALTER TABLE {namespace}.{from} RENAME TO {to};\n"))
                }
                Change::RenameColumn { table, from, to } => sql.push_str(&format!(
                    "ALTER TABLE {namespace}.{table} RENAME COLUMN {from} TO {to};\n"
                )),
                Change::RenameIndex { from, to } => {
                    sql.push_str(&format!("ALTER INDEX {namespace}.{from} RENAME TO {to};\n"))
                }
                Change::AlterColumn(table, name, action) => sql.push_str(&format!(
                    "ALTER TABLE {namespace}.{table} ALTER COLUMN {name} {};\n",
                    alteration(*action)
                )),
                Change::DropColumn(table, name) => sql.push_str(&format!(
                    "ALTER TABLE {namespace}.{table} DROP COLUMN {name} RESTRICT;\n"
                )),
                Change::DropTable(table) => {
                    sql.push_str(&format!("DROP TABLE {namespace}.{table} RESTRICT;\n"))
                }
                Change::DropIndex(name) => {
                    sql.push_str(&format!("DROP INDEX {namespace}.{name} RESTRICT;\n"))
                }
                Change::CreateIndex(index) => sql.push_str(&index_sql(&namespace, index, false)),
                Change::Index {
                    name,
                    table,
                    columns,
                    unique,
                    predicate,
                } => {
                    let mut index = Index::new(name, table);
                    index.keys = columns.iter().copied().map(IndexTerm::from).collect();
                    index.unique = *unique;
                    index.predicate = *predicate;
                    sql.push_str(&index_sql(&namespace, &index, false));
                }
                Change::ExpressionIndex {
                    name,
                    table,
                    keys,
                    unique,
                    predicate,
                } => {
                    let mut index = Index::new(name, table);
                    index.keys = keys.iter().copied().map(IndexTerm::from).collect();
                    index.unique = *unique;
                    index.predicate = *predicate;
                    sql.push_str(&index_sql(&namespace, &index, false));
                }
                Change::CreateExtension(name) => sql.push_str(&format!(
                    "CREATE EXTENSION \"{name}\" WITH SCHEMA {namespace};\n"
                )),
                Change::CreateExtensionAt { name, version } => sql.push_str(&format!(
                    "CREATE EXTENSION \"{name}\" WITH SCHEMA {namespace} VERSION {};\n",
                    literal(version)
                )),
                Change::UpdateExtension { name, to } => sql.push_str(&format!(
                    "ALTER EXTENSION \"{name}\" UPDATE TO {};\n",
                    literal(to)
                )),
                Change::DropExtension(name) => {
                    sql.push_str(&format!("DROP EXTENSION \"{name}\" RESTRICT;\n"))
                }
                Change::Sql(raw) => {
                    sql.push_str(raw);
                    if !raw.ends_with('\n') {
                        sql.push('\n');
                    }
                }
            }
            if sql.len() > 8192 {
                return Err(SchemaError::TooLarge);
            }
        }
        Ok(sql)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pack_model::schema::{Table, Text};
    use pack_model::Migration;

    #[test]
    fn timestamp_pair_uses_one_statement_clock_without_changing_legacy_defaults() {
        let table = Table::new("items")
            .add("id", Kind::Identity)
            .add("legacy", Kind::Timestamp { default_now: true })
            .timestamps();
        let change =
            Migration::schema(1, "items", PostgresSchema, &[Change::CreateTable(table)]).unwrap();
        for name in ["created_at", "updated_at"] {
            assert!(change.sql().contains(&format!(
                "{name} timestamptz NOT NULL DEFAULT statement_timestamp()"
            )));
        }
        assert!(change
            .sql()
            .contains("legacy timestamptz NOT NULL DEFAULT CURRENT_TIMESTAMP"));
    }

    #[test]
    fn array_columns_keep_the_element_type_and_column_nullability() {
        for (element, sql) in [
            (ArrayType::BigInt, "bigint"),
            (ArrayType::Text, "text"),
            (ArrayType::Jsonb, "jsonb"),
            (ArrayType::Boolean, "boolean"),
            (ArrayType::Decimal, "numeric"),
            (ArrayType::Uuid, "uuid"),
            (ArrayType::Binary, "bytea"),
            (ArrayType::Date, "date"),
            (ArrayType::Time, "time without time zone"),
            (ArrayType::LocalTimestamp, "timestamp without time zone"),
            (ArrayType::Timestamp, "timestamptz"),
        ] {
            let kind = Kind::Array(element);
            let table = Table::new("samples")
                .add("current_values", kind)
                .column(Column::new("previous_values", kind).nullable());
            let migration =
                Migration::schema(1, "samples", PostgresSchema, &[Change::CreateTable(table)])
                    .unwrap();
            assert_eq!(migration.sql(), format!(
                "CREATE TABLE public.samples (\n    current_values {sql}[] NOT NULL,\n    previous_values {sql}[]\n);\n"
            ));
        }
    }

    #[test]
    fn column_and_alter_defaults_share_literal_quoting() {
        let tags = DefaultValue::TextArray(&["O'Brien", r"A\B", "NULL", "", "x,y"]);
        let table = Table::new("items")
            .column(Column::new("tags", Kind::Array(ArrayType::Text)).default_value(tags))
            .column(
                Column::new("body", Kind::Jsonb)
                    .default_value(DefaultValue::Jsonb(r#"{"owner":"O'Brien"}"#)),
            );
        let migration = Migration::schema(
            1,
            "items",
            PostgresSchema,
            &[
                Change::CreateTable(table),
                Change::AlterColumn("items", "tags", AlterColumn::SetDefault(tags)),
            ],
        )
        .unwrap();
        let sql = migration.sql();
        assert_eq!(
            sql.matches(r"DEFAULT ARRAY['O''Brien', E'A\\B', 'NULL', '', 'x,y']::text[]")
                .count(),
            2
        );
        assert!(sql.contains(r#"body jsonb NOT NULL DEFAULT '{"owner":"O''Brien"}'::jsonb"#));
    }

    #[test]
    fn bytea_limits_apply_to_payload_bytes() {
        let render = |max| {
            let table = Table::new("files").add("data", Kind::Binary(max));
            Migration::schema(1, "files", PostgresSchema, &[Change::CreateTable(table)])
        };
        assert!(render(0).is_err());
        assert!(render(4096).is_err());
        for limit in [1, 4095] {
            assert!(render(limit).unwrap().sql().contains(&format!(
                "data bytea NOT NULL CHECK (octet_length(data) <= {limit})"
            )));
        }
    }

    #[test]
    fn civil_columns_have_no_session_zone_conversion() {
        let table = Table::new("hours")
            .add("service_day", Kind::Date)
            .add("opens_at", Kind::Time)
            .column(Column::new("cutoff", Kind::LocalTimestamp).nullable());
        let m =
            Migration::schema(1, "hours", PostgresSchema, &[Change::CreateTable(table)]).unwrap();
        assert!(m.sql().contains("service_day date NOT NULL"));
        assert!(m.sql().contains("opens_at time without time zone NOT NULL"));
        assert!(m.sql().contains("cutoff timestamp without time zone"));
        assert!(!m
            .sql()
            .contains("cutoff timestamp without time zone NOT NULL"));
    }

    #[test]
    fn decimal_columns_preserve_input_scale() {
        let table = Table::new("rates")
            .add("rate", Kind::Decimal)
            .column(Column::new("discount", Kind::Decimal).nullable());
        let migration =
            Migration::schema(1, "rates", PostgresSchema, &[Change::CreateTable(table)]).unwrap();
        assert_eq!(
            migration.sql(),
            "CREATE TABLE public.rates (\n    rate numeric NOT NULL,\n    discount numeric\n);\n"
        );
    }

    #[test]
    fn fixed_decimal_bounds_and_nullability_survive_rendering() {
        let table = Table::new("rates")
            .add(
                "fee",
                Kind::FixedDecimal {
                    precision: 1,
                    scale: 0,
                },
            )
            .column(
                Column::new(
                    "rate",
                    Kind::FixedDecimal {
                        precision: 1000,
                        scale: 1000,
                    },
                )
                .nullable(),
            );
        let migration =
            Migration::schema(1, "rates", PostgresSchema, &[Change::CreateTable(table)]).unwrap();
        assert_eq!(
            migration.sql(),
            "CREATE TABLE public.rates (
    fee numeric(1, 0) NOT NULL CHECK (fee <> 'NaN'::numeric),
    rate numeric(1000, 1000) CHECK (rate <> 'NaN'::numeric)
);
"
        );
    }

    #[test]
    fn literals_and_unique_index_are_deterministic() {
        let items = Table::new("items")
            .add(
                "label",
                Text::new()
                    .one_of(&["O'Brien", "A\\B"])
                    .default_value("O'Brien"),
            )
            .column(Column::new("visible", Kind::Boolean(Some(false))).nullable());
        let migration = Migration::schema(
            1,
            "items",
            PostgresSchema,
            &[
                Change::CreateTable(items),
                Change::Index {
                    name: "items_by_label",
                    table: "items",
                    columns: &["label"],
                    unique: true,
                    predicate: None,
                },
            ],
        )
        .unwrap();
        assert_eq!(
            migration.sql(),
            "CREATE TABLE public.items (
    label text NOT NULL DEFAULT 'O''Brien' CHECK (label IN ('O''Brien',E'A\\\\B')),
    visible boolean DEFAULT FALSE
);
CREATE UNIQUE INDEX items_by_label ON public.items (label);
"
        );
    }

    #[test]
    fn extension_versions_are_literals_and_updates_target_the_database() {
        let migration = Migration::schema(
            1,
            "search",
            PostgresSchema::in_schema("addons"),
            &[
                Change::CreateExtensionAt {
                    name: "pg_trgm",
                    version: "1.5",
                },
                Change::UpdateExtension {
                    name: "pg_trgm",
                    to: "2.0-rc1's",
                },
            ],
        )
        .unwrap();
        assert_eq!(
            migration.sql(),
            concat!(
                "CREATE EXTENSION \"pg_trgm\" WITH SCHEMA \"addons\" VERSION '1.5';\n",
                "ALTER EXTENSION \"pg_trgm\" UPDATE TO '2.0-rc1''s';\n",
            )
        );
        assert!(migration.down_sql().is_none());
    }

    #[test]
    fn extension_indexes_qualify_each_class_before_key_ordering() {
        let search = Index::new("search", "items")
            .using(IndexMethod::Gin)
            .key(OperatorClass::GinTrgm("addons").on("title"))
            .key(OperatorClass::JsonbPath.on("info"));
        let prefix = Index::new("prefix", "items").order_by(
            OperatorClass::TextPattern.on(IndexKey::Lower("title")),
            Order::Asc,
        );
        let migration = Migration::reversible_schema(
            1,
            "search",
            PostgresSchema::in_schema("addons"),
            &[
                Change::CreateExtension("pg_trgm"),
                Change::CreateIndex(search),
                Change::CreateIndex(prefix),
            ],
            &[
                Change::DropIndex("prefix"),
                Change::DropIndex("search"),
                Change::DropExtension("pg_trgm"),
            ],
        )
        .unwrap();
        assert_eq!(migration.sql(), concat!(
            "CREATE EXTENSION \"pg_trgm\" WITH SCHEMA \"addons\";\n",
            "CREATE INDEX search ON \"addons\".items USING gin (title \"addons\".\"gin_trgm_ops\", info \"pg_catalog\".\"jsonb_path_ops\");\n",
            "CREATE INDEX prefix ON \"addons\".items (lower(title COLLATE \"C\") \"pg_catalog\".\"text_pattern_ops\" ASC);\n"
        ));
        assert_eq!(
            migration.down_sql(),
            Some(concat!(
                "DROP INDEX \"addons\".prefix RESTRICT;\n",
                "DROP INDEX \"addons\".search RESTRICT;\n",
                "DROP EXTENSION \"pg_trgm\" RESTRICT;\n"
            ))
        );
    }

    #[test]
    fn concurrent_indexes_preserve_options_and_validate_before_checkout() {
        let index = Index::new("ranked", "entries")
            .order_by("rank", Order::Desc)
            .include(&["id"])
            .unique()
            .predicate(IndexPredicate::IsNotNull("rank"));
        assert_eq!(
            concurrent_sql("archive", &index).unwrap(),
            r#"CREATE UNIQUE INDEX CONCURRENTLY ranked ON "archive".entries (rank DESC) INCLUDE (id) WHERE rank IS NOT NULL"#
        );
        let db = Postgres::new(1, "pack", "test").unwrap();
        let wait = Duration::from_secs(1);
        assert!(matches!(
            db.create_index_concurrently("public", &Index::new("bad", "entries").key("a b"), wait),
            Err(ConcurrentIndexError::Schema(_))
        ));
        assert!(matches!(
            db.drop_index_concurrently("public", "a.b", wait),
            Err(ConcurrentIndexError::Schema(_))
        ));
        assert!(matches!(
            db.create_index_concurrently("a.b", &index, wait),
            Err(ConcurrentIndexError::Schema(_))
        ));
    }

    #[test]
    fn ordered_expression_index_distinguishes_keys_from_included_values() {
        let index = Index::new("active_code", "listings")
            .key("shop")
            .order_by(IndexKey::Lower("code"), Order::DescNullsLast)
            .include(&["code", "price"])
            .unique()
            .nulls_not_distinct()
            .predicate(IndexPredicate::IsNull("retired"));
        let change = Migration::schema(
            1,
            "listings",
            PostgresSchema::in_schema("shop"),
            &[Change::CreateIndex(index)],
        )
        .unwrap();
        assert_eq!(
            change.sql(),
            concat!(
                "CREATE UNIQUE INDEX active_code ON \"shop\".listings ",
                "(shop, lower(code COLLATE \"C\") DESC NULLS LAST) ",
                "INCLUDE (code, price) NULLS NOT DISTINCT WHERE retired IS NULL;\n"
            )
        );
    }

    #[test]
    fn partial_unique_indexes_render_the_selected_null_test() {
        for (test, expected) in [
            (IndexPredicate::IsNull("retired"), "IS NULL"),
            (IndexPredicate::IsNotNull("retired"), "IS NOT NULL"),
        ] {
            let change = Change::Index {
                name: "current_price",
                table: "prices",
                columns: &["supplier_id", "sku"],
                unique: true,
                predicate: Some(test),
            };
            let migration = Migration::schema(1, "prices", PostgresSchema, &[change]).unwrap();
            assert_eq!(migration.sql(), format!("CREATE UNIQUE INDEX current_price ON public.prices (supplier_id, sku) WHERE retired {expected};\n"));
        }
    }

    #[test]
    fn schema_prefix_qualifies_objects_without_rewriting_sql_or_values() {
        use pack_model::schema::Uuid;
        let changes = [
            Change::Sql("SELECT 'public.logs';"),
            Change::CreateTable(
                Table::new("logs")
                    .add("message", Text::new().default_value("public.logs"))
                    .add("source", Uuid::new().references("sources", "id")),
            ),
            Change::ExpressionIndex {
                name: "logs_by_message",
                table: "logs",
                keys: &[IndexKey::Lower("message")],
                unique: false,
                predicate: Some(IndexPredicate::IsNotNull("message")),
            },
        ];
        let compile =
            |name| Migration::schema(1, "logs", PostgresSchema::in_schema(name), &changes);
        for invalid in ["", "a.b", "two words", "a\"b"] {
            assert_eq!(
                compile(invalid).err(),
                Some(SchemaError::InvalidIdentifier(invalid))
            );
        }
        assert_eq!(
            compile("public").unwrap().sql(),
            Migration::schema(1, "logs", PostgresSchema, &changes)
                .unwrap()
                .sql()
        );
        assert_eq!(compile("group").unwrap().sql(),concat!(
            "SELECT 'public.logs';\nCREATE TABLE \"group\".logs (\n",
            "    message text NOT NULL DEFAULT 'public.logs',\n",
            "    source uuid NOT NULL REFERENCES \"group\".sources(id)\n);\n",
            "CREATE INDEX logs_by_message ON \"group\".logs (lower(message COLLATE \"C\")) WHERE message IS NOT NULL;\n"
        ));
    }

    #[test]
    fn named_constraints_keep_check_values_and_timing_separate() {
        use pack_model::schema::{Check, Unique};
        let sql = Migration::schema(
            1,
            "schedule",
            PostgresSchema::in_schema("stage"),
            &[
                Change::AddCheck(
                    Check::new(
                        "allowed",
                        "slots",
                        CheckExpr::Text("label", Compare::Ne, "O'Brien"),
                    )
                    .not_valid(),
                ),
                Change::AddUnique(
                    Unique::new("position", "slots", &["org", "rank"])
                        .nulls_not_distinct()
                        .deferrable(Deferrable::InitiallyDeferred),
                ),
                Change::AddExclusion(
                    Exclusion::new(
                        "reserved",
                        "slots",
                        ExclusionMethod::Gist,
                        &[Exclude::Overlaps("during")],
                    )
                    .predicate(IndexPredicate::IsNull("cancelled_at"))
                    .deferrable(Deferrable::InitiallyImmediate),
                ),
            ],
        )
        .unwrap();
        assert_eq!(
            sql.sql(),
            r#"ALTER TABLE "stage".slots ADD CONSTRAINT allowed CHECK (label <> 'O''Brien') NOT VALID;
ALTER TABLE "stage".slots ADD CONSTRAINT position UNIQUE NULLS NOT DISTINCT (org, rank) DEFERRABLE INITIALLY DEFERRED;
ALTER TABLE "stage".slots ADD CONSTRAINT reserved EXCLUDE USING gist (during WITH &&) WHERE (cancelled_at IS NULL) DEFERRABLE INITIALLY IMMEDIATE;
"#
        );
    }

    #[test]
    fn foreign_keys_qualify_both_tables_and_preserve_mapping_order() {
        let link = ForeignKey::new(
            "song_owner",
            "songs",
            "lists",
            &[("tenant", "org"), ("list_id", "id")],
        );
        let sql = Migration::schema(
            1,
            "links",
            PostgresSchema::in_schema("music"),
            &[
                Change::AddForeignKey(link),
                Change::DropConstraint("songs", "song_owner"),
                Change::AddForeignKey(
                    link.match_full()
                        .on_delete(ForeignKeyAction::SetNull)
                        .on_update(ForeignKeyAction::Cascade)
                        .deferrable(Deferrable::InitiallyImmediate)
                        .not_valid(),
                ),
                Change::ValidateConstraint("songs", "song_owner"),
            ],
        )
        .unwrap();
        assert_eq!(
            sql.sql(),
            r#"ALTER TABLE "music".songs ADD CONSTRAINT song_owner FOREIGN KEY (tenant, list_id) REFERENCES "music".lists (org, id);
ALTER TABLE "music".songs DROP CONSTRAINT song_owner RESTRICT;
ALTER TABLE "music".songs ADD CONSTRAINT song_owner FOREIGN KEY (tenant, list_id) REFERENCES "music".lists (org, id) MATCH FULL ON DELETE SET NULL ON UPDATE CASCADE DEFERRABLE INITIALLY IMMEDIATE NOT VALID;
ALTER TABLE "music".songs VALIDATE CONSTRAINT song_owner;
"#
        );
    }

    #[test]
    fn alterations_qualify_sources_and_escape_defaults() {
        use AlterColumn::*;
        let script = Migration::schema(
            2,
            "prices",
            PostgresSchema::in_schema("shop"),
            &[
                Change::RenameTable {
                    from: "items",
                    to: "offers",
                },
                Change::RenameColumn {
                    table: "offers",
                    from: "name",
                    to: "title",
                },
                Change::AlterColumn(
                    "offers",
                    "title",
                    SetDefault(DefaultValue::Text("O'Brien; A\\B")),
                ),
                Change::AlterColumn("offers", "cost", DropDefault),
                Change::AlterColumn(
                    "offers",
                    "cost",
                    Type(ColumnType::FixedDecimal {
                        precision: 8,
                        scale: 2,
                    }),
                ),
                Change::AlterColumn("offers", "cost", SetDefault(DefaultValue::Decimal("12.50"))),
                Change::AlterColumn("offers", "cost", SetNotNull),
                Change::AlterColumn("offers", "cost", DropNotNull),
                Change::RenameIndex {
                    from: "by_name",
                    to: "by_title",
                },
                Change::DropIndex("by_title"),
                Change::DropColumn("offers", "retired"),
                Change::DropTable("staging"),
            ],
        )
        .unwrap();
        assert_eq!(
            script.sql(),
            r#"ALTER TABLE "shop".items RENAME TO offers;
ALTER TABLE "shop".offers RENAME COLUMN name TO title;
ALTER TABLE "shop".offers ALTER COLUMN title SET DEFAULT E'O''Brien; A\\B';
ALTER TABLE "shop".offers ALTER COLUMN cost DROP DEFAULT;
ALTER TABLE "shop".offers ALTER COLUMN cost TYPE numeric(8, 2);
ALTER TABLE "shop".offers ALTER COLUMN cost SET DEFAULT '12.50'::numeric;
ALTER TABLE "shop".offers ALTER COLUMN cost SET NOT NULL;
ALTER TABLE "shop".offers ALTER COLUMN cost DROP NOT NULL;
ALTER INDEX "shop".by_name RENAME TO by_title;
DROP INDEX "shop".by_title RESTRICT;
ALTER TABLE "shop".offers DROP COLUMN retired RESTRICT;
DROP TABLE "shop".staging RESTRICT;
"#
        );
    }

    #[test]
    fn script_limit_counts_rendered_bytes_including_line_endings() {
        let mut changes = Vec::new();
        for _ in 0..1024 {
            changes.push(Change::Sql("VALUES;"));
        }
        assert_eq!(
            Migration::schema(1, "limit", PostgresSchema, &changes)
                .unwrap()
                .sql()
                .len(),
            8192
        );
        changes.push(Change::Sql("SELECT 1;"));
        assert_eq!(
            Migration::schema(1, "over", PostgresSchema, &changes).err(),
            Some(SchemaError::TooLarge)
        );
    }
}
