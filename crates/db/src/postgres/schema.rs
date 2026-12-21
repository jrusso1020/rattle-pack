//! PostgreSQL DDL for explicitly qualified tables. Formatting is part of migration history.
use pack_model::schema::{
    identifier, ArrayType, Change, Column, IndexKey, IndexPredicate, Kind, RangeType, Schema,
    SchemaDialect, SchemaError,
};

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

fn column(namespace: &str, c: &Column) -> String {
    let name = c.name;
    let ty = match c.kind {
        Kind::Identity => {
            return format!(
                "{name} bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY CHECK ({name} > 0)"
            )
        }
        Kind::Array(element) => match element {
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
        Kind::Text(_) => "text",
        Kind::Range(element) => match element {
            RangeType::Integer => "int4range",
            RangeType::BigInt => "int8range",
            RangeType::Decimal => "numrange",
            RangeType::Date => "daterange",
            RangeType::LocalTimestamp => "tsrange",
            RangeType::Timestamp => "tstzrange",
        },
        Kind::Jsonb => "jsonb",
        Kind::Binary(_) => "bytea",
        Kind::BigInt(_) => "bigint",
        Kind::Boolean(_) => "boolean",
        Kind::Decimal | Kind::FixedDecimal { .. } => "numeric",
        Kind::Date => "date",
        Kind::Time => "time without time zone",
        Kind::LocalTimestamp => "timestamp without time zone",
        Kind::Timestamp { .. } | Kind::StatementTimestamp => "timestamptz",
        Kind::Uuid(_) => "uuid",
    };
    let mut sql = format!("{name} {ty}");
    if let Kind::FixedDecimal { precision, scale } = c.kind {
        sql.push_str(&format!("({precision}, {scale})"));
    }
    if !c.nullable {
        sql.push_str(" NOT NULL");
    }
    if c.unique {
        sql.push_str(" UNIQUE");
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

fn index_sql(
    namespace: &str,
    name: &str,
    table: &str,
    columns: &str,
    unique: bool,
    predicate: Option<IndexPredicate>,
) -> String {
    let prefix = if unique { "UNIQUE " } else { "" };
    let condition = match predicate {
        None => String::new(),
        Some(IndexPredicate::IsNull(field)) => format!(" WHERE {field} IS NULL"),
        Some(IndexPredicate::IsNotNull(field)) => format!(" WHERE {field} IS NOT NULL"),
    };
    format!("CREATE {prefix}INDEX {name} ON {namespace}.{table} ({columns}){condition};\n")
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
                Change::AddColumn(table, c) => {
                    sql.push_str(&format!(
                        "ALTER TABLE {namespace}.{table} ADD COLUMN {};\n",
                        column(&namespace, c)
                    ));
                }
                Change::Index {
                    name,
                    table,
                    columns,
                    unique,
                    predicate,
                } => {
                    sql.push_str(&index_sql(
                        &namespace,
                        name,
                        table,
                        &columns.join(", "),
                        *unique,
                        *predicate,
                    ));
                }
                Change::ExpressionIndex {
                    name,
                    table,
                    keys,
                    unique,
                    predicate,
                } => {
                    let columns: Vec<_> = keys
                        .iter()
                        .map(|key| match key {
                            IndexKey::Column(name) => name.to_string(),
                            IndexKey::Lower(name) => format!(r#"lower({name} COLLATE "C")"#),
                        })
                        .collect();
                    sql.push_str(&index_sql(
                        &namespace,
                        name,
                        table,
                        &columns.join(", "),
                        *unique,
                        *predicate,
                    ));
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
