use pack_db::schema::{Change, Column, Kind, Schema, SchemaDialect, SchemaError};
pub struct SqliteSchema;
fn literal(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}
fn column(c: &Column) -> Result<String, SchemaError> {
    if c.default.is_some() {
        return Err(SchemaError::InvalidColumn(c.name));
    }
    let n = format!("\"{}\"", c.name);
    let mut s = format!("{n} ");
    match c.kind {
        Kind::Identity => s.push_str(&format!("INTEGER PRIMARY KEY CHECK({n}>0)")),
        Kind::BigInt(b) => {
            s.push_str("INTEGER");
            if b.positive {
                s.push_str(&format!(" CHECK({n}>0)"));
            }
            if let Some(d) = b.default {
                s.push_str(&format!(" DEFAULT {d}"));
            }
            if let Some((table, key)) = b.reference {
                s.push_str(&format!(" REFERENCES \"{table}\"(\"{key}\")"));
            }
        }
        Kind::Text(t) => {
            s.push_str("TEXT");
            if let Some(max) = t.printable_bytes {
                s.push_str(&format!(" CHECK(length(CAST({n} AS BLOB)) BETWEEN 1 AND {max} AND instr({n},char(0))=0 AND {n} NOT GLOB '*[^ -~]*' AND trim({n})<>'')"));
            }
            if t.choices.is_some() {
                return Err(SchemaError::InvalidColumn(c.name));
            }
            if let Some(d) = t.default {
                s.push_str(&format!(" DEFAULT {}", literal(d)));
            }
        }
        Kind::Uuid(u) => {
            s.push_str("TEXT");
            if u.default_random {
                s.push_str(" DEFAULT (lower(hex(randomblob(4)))||'-'||lower(hex(randomblob(2)))||'-'||lower(hex(randomblob(2)))||'-'||lower(hex(randomblob(2)))||'-'||lower(hex(randomblob(6))))");
            }
            if let Some((table, key)) = u.reference {
                s.push_str(&format!(" REFERENCES \"{table}\"(\"{key}\")"));
            }
        }
        Kind::Timestamp { default_now } => {
            s.push_str("TEXT");
            if default_now {
                s.push_str(" DEFAULT (strftime('%Y-%m-%d %H:%M:%f','now') || '+00')");
            }
        }
        _ => return Err(SchemaError::InvalidColumn(c.name)),
    }
    if !c.nullable {
        s.push_str(" NOT NULL");
    }
    if c.unique {
        s.push_str(" UNIQUE");
    }
    Ok(s)
}
impl SchemaDialect for SqliteSchema {
    fn render(&self, schema: &Schema) -> Result<String, SchemaError> {
        let mut out = Vec::new();
        for change in schema.changes() {
            out.push(match change {
                Change::CreateTable(t) => {
                    let mut cols = t
                        .columns
                        .iter()
                        .map(column)
                        .collect::<Result<Vec<_>, _>>()?;
                    if let Some(keys) = t.primary_key {
                        cols.push(format!(
                            "PRIMARY KEY({})",
                            keys.iter()
                                .map(|k| format!("\"{k}\""))
                                .collect::<Vec<_>>()
                                .join(",")
                        ));
                    }
                    format!("CREATE TABLE public.\"{}\"({})", t.name, cols.join(","))
                }
                Change::AddColumn(t, c) => {
                    format!("ALTER TABLE public.\"{t}\" ADD COLUMN {}", column(c)?)
                }
                Change::DropTable(t) => format!("DROP TABLE public.\"{t}\""),
                Change::Sql(sql) => sql.to_string(),
                _ => return Err(SchemaError::InvalidSql),
            });
        }
        Ok(out.join(";\n"))
    }
}
