//! Offline comparison of canonical format-1 snapshots.
use super::{SchemaInfo, SchemaSnapshot, TableInfo, MAX_BYTES, MAX_OBJECTS};
use pack_model::{BindValue, Jsonb};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, PartialEq, Eq)]
pub enum SnapshotError {
    TooLarge,
    /// One-based line number. Never include definitions in diagnostics.
    InvalidLine(usize),
    NamespaceMismatch,
}

/// Object names are local to the containing table.
#[derive(Debug, PartialEq, Eq)]
pub enum Object {
    Table,
    Column(String),
    ColumnOrder,
    Constraint(String),
    Index(String),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Difference {
    Missing,
    Unexpected,
    Changed,
}

/// Identifies what changed without copying default expressions or SQL.
#[derive(Debug, PartialEq, Eq)]
pub struct Drift {
    pub table: String,
    pub object: Object,
    pub kind: Difference,
}

#[derive(Debug, PartialEq, Eq)]
pub struct SchemaDiff {
    pub expected_version: usize,
    pub actual_version: usize,
    pub differences: Vec<Drift>,
}

impl std::fmt::Display for Drift {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kind = match self.kind {
            Difference::Missing => "Missing",
            Difference::Unexpected => "Unexpected",
            Difference::Changed => "Changed",
        };
        let table = &self.table;
        match &self.object {
            Object::Table => write!(f, "{kind} table {table:?}"),
            Object::Column(name) => write!(f, "{kind} column {name:?} on {table:?}"),
            Object::ColumnOrder => write!(f, "{kind} column order on {table:?}"),
            Object::Constraint(name) => write!(f, "{kind} constraint {name:?} on {table:?}"),
            Object::Index(name) => write!(f, "{kind} index {name:?} on {table:?}"),
        }
    }
}

impl SchemaDiff {
    pub fn is_empty(&self) -> bool {
        self.expected_version == self.actual_version && self.differences.is_empty()
    }

    fn record(&mut self, table: &str, object: Object, kind: Difference) {
        self.differences.push(Drift {
            table: table.to_owned(),
            object,
            kind,
        });
    }
}

fn record(line: &str, number: usize) -> Result<Jsonb, SnapshotError> {
    let invalid = SnapshotError::InvalidLine(number);
    let item = Jsonb::parse(line.as_bytes()).map_err(|_| SnapshotError::InvalidLine(number))?;
    // Jsonb normalizes duplicate keys. Require the exact encoding emitted
    // by schema_snapshot so ambiguous inputs cannot silently pass a check.
    if item.to_bind_bytes() != line.as_bytes() {
        return Err(invalid);
    }
    Ok(item)
}

fn name(item: &Jsonb, key: &str) -> Option<String> {
    let value = item.get(key)?.as_str()?;
    (!value.is_empty() && value.len() <= 63).then(|| value.to_owned())
}

impl SchemaSnapshot {
    /// Parse the exact JSON Lines format produced by [Self::as_str].
    /// Uses the live catalog's byte, object and per-record limits.
    pub fn parse(source: &str) -> Result<Self, SnapshotError> {
        use SnapshotError::{InvalidLine, TooLarge};
        if source.len() > MAX_BYTES {
            return Err(TooLarge);
        }
        if !source.ends_with('\n') {
            return Err(InvalidLine(
                source.bytes().filter(|b| *b == b'\n').count() + 1,
            ));
        }
        let mut lines = source.split_terminator('\n');
        let header = record(lines.next().ok_or(InvalidLine(1))?, 1)?;
        if header.as_object().map(|o| o.len()) != Some(3)
            || header
                .get("format")
                .and_then(Jsonb::as_number)
                .map(|n| n.as_str())
                != Some("1")
        {
            return Err(InvalidLine(1));
        }
        let version = header
            .get("version")
            .and_then(Jsonb::as_number)
            .and_then(|n| n.as_str().parse::<usize>().ok())
            .ok_or(InvalidLine(1))?;
        let mut schema = SchemaInfo {
            name: name(&header, "schema").ok_or(InvalidLine(1))?,
            tables: Vec::new(),
        };
        let mut columns = BTreeSet::new();
        for (index, line) in lines.enumerate() {
            if index >= MAX_OBJECTS {
                return Err(TooLarge);
            }
            let number = index + 2;
            let item = record(line, number)?;
            let invalid = InvalidLine(number);
            let fields = item.as_object().ok_or(InvalidLine(number))?.len();
            // Share field decoding and parent checks with live introspection.
            schema.push(&item).map_err(|_| InvalidLine(number))?;
            let table = schema.tables.last().ok_or(InvalidLine(number))?;
            let valid = if item.get("partitioned").is_some() {
                columns.clear();
                fields == 2
                    && name(&item, "table").is_some()
                    && !(schema.name == "public" && table.name == "pack_migrations")
            } else if item.get("column").is_some() {
                fields == 6
                    && table.constraints.is_empty()
                    && table.indexes.is_empty()
                    && name(&item, "column").is_some_and(|key| columns.insert(key))
            } else if item.get("constraint").is_some() {
                fields == 7
                    && table.indexes.is_empty()
                    && name(&item, "constraint").is_some()
                    && ordered(&table.constraints, |c| &c.name)
            } else {
                fields == 6
                    && name(&item, "index").is_some()
                    && ordered(&table.indexes, |i| &i.name)
            };
            if !valid {
                return Err(invalid);
            }
        }
        Ok(Self {
            version,
            schema,
            lines: source.to_owned(),
        })
    }

    /// Compare this reviewed snapshot with an observed snapshot. A missing
    /// or unexpected table is reported once, without listing its children.
    pub fn diff(&self, actual: &Self) -> Result<SchemaDiff, SnapshotError> {
        if self.schema.name != actual.schema.name {
            return Err(SnapshotError::NamespaceMismatch);
        }
        let mut result = SchemaDiff {
            expected_version: self.version,
            actual_version: actual.version,
            differences: Vec::new(),
        };
        let mut tables = named(&actual.schema.tables, |t| &t.name);
        for expected in &self.schema.tables {
            if let Some(found) = tables.remove(expected.name.as_str()) {
                compare_table(&mut result, expected, found);
            } else {
                result.record(&expected.name, Object::Table, Difference::Missing);
            }
        }
        for name in tables.keys() {
            result.record(name, Object::Table, Difference::Unexpected);
        }
        Ok(result)
    }
}

// The parser calls this immediately after appending a sorted object.
fn ordered<T>(items: &[T], key: fn(&T) -> &str) -> bool {
    let [.., a, b] = items else {
        return true;
    };
    key(a) < key(b)
}

fn named<T>(items: &[T], key: fn(&T) -> &str) -> BTreeMap<&str, &T> {
    items.iter().map(|item| (key(item), item)).collect()
}

fn compare_table(diff: &mut SchemaDiff, expected: &TableInfo, actual: &TableInfo) {
    let table = &expected.name;
    if expected.partitioned != actual.partitioned {
        diff.record(table, Object::Table, Difference::Changed);
    }
    compare(
        diff,
        table,
        &expected.columns,
        &actual.columns,
        |c| &c.name,
        Object::Column,
    );
    compare(
        diff,
        table,
        &expected.constraints,
        &actual.constraints,
        |c| &c.name,
        Object::Constraint,
    );
    compare(
        diff,
        table,
        &expected.indexes,
        &actual.indexes,
        |i| &i.name,
        Object::Index,
    );

    // Compare only surviving names so inserting or removing one column
    // never marks every subsequent position as changed.
    let left: BTreeSet<_> = expected.columns.iter().map(|c| &c.name).collect();
    let right: BTreeSet<_> = actual.columns.iter().map(|c| &c.name).collect();
    let before = expected
        .columns
        .iter()
        .map(|c| &c.name)
        .filter(|n| right.contains(n));
    let after = actual
        .columns
        .iter()
        .map(|c| &c.name)
        .filter(|n| left.contains(n));
    if !before.eq(after) {
        diff.record(table, Object::ColumnOrder, Difference::Changed);
    }
}

fn compare<T: Eq>(
    diff: &mut SchemaDiff,
    table: &str,
    expected: &[T],
    actual: &[T],
    key: fn(&T) -> &str,
    object: fn(String) -> Object,
) {
    let mut remaining = named(actual, key);
    for item in expected {
        let name = key(item);
        let kind = match remaining.remove(name) {
            None => Difference::Missing,
            Some(found) if found != item => Difference::Changed,
            Some(_) => continue,
        };
        diff.record(table, object(name.to_owned()), kind);
    }
    for name in remaining.keys() {
        diff.record(table, object(name.to_string()), Difference::Unexpected);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str = "{\"format\": 1, \"schema\": \"public\", \"version\": 5}\n";
    const TABLE: &str = "{\"partitioned\": false, \"table\": \"items\"}\n";

    fn column(name: &str) -> String {
        format!("{{\"column\": \"{name}\", \"expression\": null, \"generation\": \"plain\", \"nullable\": true, \"table\": \"items\", \"type\": \"text\"}}\n")
    }

    fn parse(text: &str) -> SchemaSnapshot {
        SchemaSnapshot::parse(text).unwrap()
    }

    #[test]
    fn invalid_snapshots_never_turn_into_clean_comparisons() {
        let body = format!("{HEADER}{TABLE}{}", column("title"));
        for bad in [
            String::new(),
            body.trim_end().to_owned(),
            body.replace("format\": 1", "format\": 2"),
            body.replace("version\": 5", "version\": -1"),
            body.replace(TABLE, ""),
            body.replace("true", "true, \"unknown\": false"),
            body.replace("true", "false, \"nullable\": true"),
            body.replace("\"plain\"", "\"default\""),
            format!("{body}{}", column("title")),
            format!("{body}{TABLE}"),
            format!("{HEADER}{TABLE}private literal\n"),
        ] {
            assert!(SchemaSnapshot::parse(&bad).is_err());
        }
        assert!(matches!(
            SchemaSnapshot::parse(&" ".repeat(MAX_BYTES + 1)),
            Err(SnapshotError::TooLarge)
        ));
        let empty = parse(HEADER);
        assert!(empty
            .diff(&parse(&HEADER.replace("public", "other")))
            .is_err());
        let old = parse(&HEADER.replace('5', "4"));
        let diff = old.diff(&empty).unwrap();
        assert!(!diff.is_empty());
        assert!(diff.differences.is_empty());
    }

    #[test]
    fn compare_surviving_columns_in_physical_order_without_cascading_changes() {
        let (a, b, c) = (column("a"), column("b"), column("c"));
        let snapshot = |cols: String| parse(&format!("{HEADER}{TABLE}{cols}"));
        let before = snapshot(format!("{a}{b}{c}"));
        let after = snapshot(format!("{b}{c}{}", column("d")));
        let diff = before.diff(&after).unwrap();
        assert_eq!(diff.differences.len(), 2);
        assert_eq!(diff.differences[0].kind, Difference::Missing);
        assert_eq!(diff.differences[0].object, Object::Column("a".into()));
        assert_eq!(diff.differences[1].kind, Difference::Unexpected);
        let reordered = snapshot(format!("{a}{c}{b}"));
        let diff = before.diff(&reordered).unwrap();
        assert_eq!(diff.differences.len(), 1);
        assert_eq!(diff.differences[0].object, Object::ColumnOrder);
        assert_eq!(before.diff(&parse(HEADER)).unwrap().differences.len(), 1);
    }

    #[test]
    fn compare_metadata_by_table_without_reporting_definitions() {
        let check = "{\"constraint\": \"ok\", \"deferrable\": false, \"definition\": \"private literal\", \"initially_deferred\": false, \"kind\": \"check\", \"table\": \"items\", \"validated\": true}\n";
        let table = format!("{TABLE}{}{check}", column("body"));
        let original = format!("{HEADER}{table}{}", table.replace("items", "other"));
        let before = parse(&original);
        assert!(before.diff(&before).unwrap().is_empty());
        let after = parse(
            &original
                .replacen("literal", "value", 1)
                .replacen("text", "integer", 1),
        );
        let diff = before.diff(&after).unwrap();
        assert_eq!(diff.differences.len(), 2);
        assert!(diff
            .differences
            .iter()
            .all(|d| d.table == "items" && d.kind == Difference::Changed));
        assert_eq!(diff.differences[1].object, Object::Constraint("ok".into()));
        assert!(!format!("{diff:?}").contains("private"));
        let quoted = parse(&original.replacen("ok", r"line\nbreak", 1));
        let report = before.diff(&quoted).unwrap();
        assert_eq!(
            report.differences[1].to_string(),
            r#"Unexpected constraint "line\nbreak" on "items""#
        );
    }
}
