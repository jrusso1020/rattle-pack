//! Ordered, application-authored schema changes. No connection is required.
//! Only a dialect sees SQL. Identifiers and literals have separate roles.
use super::verified;

type Name = &'static str;
type Names = &'static [&'static str];

#[derive(Clone, Copy, Default)]
pub struct Text {
    pub printable_bytes: Option<u16>,
    pub choices: Option<Names>,
    pub default: Option<Name>,
}

impl Text {
    pub fn new() -> Self {
        Self::default()
    }

    /// Nonblank printable ASCII, limited by bytes.
    pub fn printable(mut self, max: u16) -> Self {
        self.printable_bytes = Some(max);
        self
    }

    pub fn one_of(mut self, values: Names) -> Self {
        self.choices = Some(values);
        self
    }

    pub fn default_value(mut self, value: Name) -> Self {
        self.default = Some(value);
        self
    }
}

#[derive(Clone, Copy, Default)]
pub struct BigInt {
    pub positive: bool,
    pub default: Option<i64>,
    pub reference: Option<(Name, Name)>,
}

impl BigInt {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn positive(mut self) -> Self {
        self.positive = true;
        self
    }

    pub fn default_value(mut self, value: i64) -> Self {
        self.default = Some(value);
        self
    }

    pub fn references(mut self, table: Name, column: Name) -> Self {
        self.reference = Some((table, column));
        self
    }
}

#[derive(Clone, Copy)]
pub enum Kind {
    /// Generated positive bigint primary key.
    Identity,
    BigInt(BigInt),
    Text(Text),
    Boolean(Option<bool>),
    Timestamp {
        default_now: bool,
    },
}

impl From<BigInt> for Kind {
    fn from(value: BigInt) -> Self {
        Self::BigInt(value)
    }
}

impl From<Text> for Kind {
    fn from(value: Text) -> Self {
        Self::Text(value)
    }
}

/// Required unless explicitly marked nullable.
#[derive(Clone, Copy)]
pub struct Column {
    pub name: Name,
    pub kind: Kind,
    pub nullable: bool,
    pub unique: bool,
}

impl Column {
    pub fn new<T: Into<Kind>>(name: Name, kind: T) -> Self {
        Self {
            name,
            kind: kind.into(),
            nullable: false,
            unique: false,
        }
    }

    pub fn nullable(mut self) -> Self {
        self.nullable = true;
        self
    }

    pub fn unique(mut self) -> Self {
        self.unique = true;
        self
    }
}

pub struct Table {
    pub name: Name,
    pub columns: Vec<Column>,
    pub primary_key: Option<Names>,
}

impl Table {
    pub fn new(name: Name) -> Self {
        Self {
            name,
            columns: Vec::new(),
            primary_key: None,
        }
    }

    /// Add a required column. Use `column` to mark it nullable or unique.
    pub fn add<T: Into<Kind>>(self, name: Name, kind: T) -> Self {
        self.column(Column::new(name, kind))
    }

    pub fn column(mut self, column: Column) -> Self {
        self.columns.push(column);
        self
    }

    /// For a natural or composite key, instead of a generated identity.
    pub fn primary_key(mut self, columns: Names) -> Self {
        self.primary_key = Some(columns);
        self
    }
}

/// A static partial-index condition. No application values or SQL fragments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexPredicate {
    IsNull(Name),
    IsNotNull(Name),
}

impl IndexPredicate {
    pub fn column(self) -> Name {
        match self {
            Self::IsNull(name) | Self::IsNotNull(name) => name,
        }
    }
}

pub enum Change {
    CreateTable(Table),
    AddColumn(Name, Column),
    Index {
        name: Name,
        table: Name,
        columns: Names,
        unique: bool,
        predicate: Option<IndexPredicate>,
    },
    /// A complete, trusted statement or script, including terminators.
    Sql(&'static str),
}

#[derive(Debug, PartialEq, Eq)]
pub enum SchemaError {
    Empty,
    InvalidIdentifier(Name),
    Duplicate(Name),
    InvalidColumn(Name),
    InvalidKey(Name),
    TableNotCreated(Name),
    InvalidSql,
    TooLarge,
}

/// The only input to an adapter. Constructed after preflight.
pub struct Schema<'a>(&'a [Change]);

impl<'a> Schema<'a> {
    pub fn changes(&self) -> &'a [Change] {
        self.0
    }
}

/// A renderer receives validated steps in declaration order.
pub trait SchemaDialect {
    fn render(&self, schema: &Schema) -> Result<String, SchemaError>;
}

fn identifier(name: Name) -> Result<(), SchemaError> {
    if !verified::valid_identifier(name.as_bytes()) {
        return Err(SchemaError::InvalidIdentifier(name));
    }
    Ok(())
}

fn allowed(value: &str, limit: Option<u16>) -> bool {
    if value.as_bytes().contains(&0) {
        return false;
    }
    match limit {
        None => true,
        Some(max) => verified::text_code(value.as_bytes(), max) == 0,
    }
}

fn column(c: &Column) -> Result<(), SchemaError> {
    identifier(c.name)?;
    let invalid = SchemaError::InvalidColumn(c.name);
    match c.kind {
        Kind::Identity if c.nullable || c.unique => return Err(invalid),
        Kind::BigInt(number) => {
            if let Some((table, key)) = number.reference {
                identifier(table)?;
                identifier(key)?;
            }
            if number.positive && number.default.unwrap_or(1) <= 0 {
                return Err(invalid);
            }
        }
        Kind::Text(text) => {
            if text.printable_bytes == Some(0) {
                return Err(invalid);
            }
            if let Some(choices) = text.choices {
                if choices.is_empty() {
                    return Err(invalid);
                }
                for (i, value) in choices.iter().enumerate() {
                    if !allowed(value, text.printable_bytes) || choices[..i].contains(value) {
                        return Err(invalid);
                    }
                }
            }
            if let Some(value) = text.default {
                if !allowed(value, text.printable_bytes)
                    || text.choices.is_some_and(|values| !values.contains(&value))
                {
                    return Err(invalid);
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn key(table: Name, columns: Names) -> Result<(), SchemaError> {
    if columns.is_empty() {
        return Err(SchemaError::InvalidKey(table));
    }
    for (i, name) in columns.iter().enumerate() {
        identifier(name)?;
        if columns[..i].contains(name) {
            return Err(SchemaError::Duplicate(name));
        }
    }
    Ok(())
}

// Only facts declared in this version are available offline. PostgreSQL
// checks prior versions, raw SQL and foreign-key uniqueness in the transaction.
#[derive(Default)]
struct Catalog {
    declared: Vec<Name>,
    tables: Vec<Name>,
    relations: Vec<Name>,
    fields: Vec<(Name, Column)>,
    keys: Vec<Name>,
}

impl Catalog {
    fn relation(&mut self, name: Name) -> Result<(), SchemaError> {
        identifier(name)?;
        if self.relations.contains(&name) {
            return Err(SchemaError::Duplicate(name));
        }
        self.relations.push(name);
        Ok(())
    }

    // A table declared by this version must already exist at its point of use.
    fn require_table(&self, table: Name) -> Result<(), SchemaError> {
        identifier(table)?;
        if self.declared.contains(&table) && !self.tables.contains(&table) {
            return Err(SchemaError::TableNotCreated(table));
        }
        Ok(())
    }

    fn field(&self, table: Name, name: Name) -> Option<Column> {
        self.fields
            .iter()
            .find(|(t, c)| *t == table && c.name == name)
            .map(|(_, c)| *c)
    }

    fn add(&mut self, table: Name, c: &Column) -> Result<(), SchemaError> {
        self.require_table(table)?;
        column(c)?;
        if self.field(table, c.name).is_some() {
            return Err(SchemaError::Duplicate(c.name));
        }
        if matches!(c.kind, Kind::Identity) {
            if self.keys.contains(&table) {
                return Err(SchemaError::InvalidKey(table));
            }
            self.keys.push(table);
        }
        self.fields.push((table, *c));
        Ok(())
    }

    fn reference(&self, c: &Column) -> Result<(), SchemaError> {
        if let Kind::BigInt(number) = c.kind {
            if let Some((table, name)) = number.reference {
                self.require_table(table)?;
                if self.tables.contains(&table)
                    && !matches!(
                        self.field(table, name).map(|field| field.kind),
                        Some(Kind::Identity | Kind::BigInt(_))
                    )
                {
                    return Err(SchemaError::InvalidKey(table));
                }
            }
        }
        Ok(())
    }

    fn create(&mut self, table: &Table) -> Result<(), SchemaError> {
        self.relation(table.name)?;
        if table.columns.is_empty() {
            return Err(SchemaError::Empty);
        }
        self.tables.push(table.name);
        if table.primary_key.is_some() {
            self.keys.push(table.name);
        }
        for c in &table.columns {
            self.add(table.name, c)?;
        }
        // Self-references may point to a later column in the same table.
        for c in &table.columns {
            self.reference(c)?;
        }
        if let Some(names) = table.primary_key {
            key(table.name, names)?;
            for name in names {
                if !self.field(table.name, name).is_some_and(|c| !c.nullable) {
                    return Err(SchemaError::InvalidKey(table.name));
                }
            }
        }
        Ok(())
    }
}

pub(super) fn validate(changes: &[Change]) -> Result<Schema<'_>, SchemaError> {
    if changes.is_empty() {
        return Err(SchemaError::Empty);
    }
    let mut catalog = Catalog::default();
    for change in changes {
        if let Change::CreateTable(table) = change {
            catalog.declared.push(table.name);
        }
    }
    for change in changes {
        match change {
            Change::CreateTable(table) => catalog.create(table)?,
            Change::AddColumn(table, c) => {
                catalog.add(table, c)?;
                catalog.reference(c)?;
            }
            Change::Index {
                name,
                table,
                columns,
                predicate,
                ..
            } => {
                catalog.relation(name)?;
                catalog.require_table(table)?;
                key(table, columns)?;
                if let Some(test) = predicate {
                    identifier(test.column())?;
                    if catalog.tables.contains(table)
                        && catalog.field(table, test.column()).is_none()
                    {
                        return Err(SchemaError::InvalidColumn(test.column()));
                    }
                }
                if catalog.tables.contains(table)
                    && columns
                        .iter()
                        .any(|name| catalog.field(table, name).is_none())
                {
                    return Err(SchemaError::InvalidKey(table));
                }
            }
            Change::Sql(sql) => {
                if sql.trim().is_empty() || sql.as_bytes().contains(&0) {
                    return Err(SchemaError::InvalidSql);
                }
            }
        }
    }
    Ok(Schema(changes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rejected(changes: &[Change]) -> SchemaError {
        validate(changes)
            .err()
            .expect("invalid declaration accepted")
    }

    #[test]
    fn partial_indexes_require_valid_known_columns() {
        let index = |name| Change::Index {
            name: "active",
            table: "items",
            columns: &["sku"],
            unique: true,
            predicate: Some(IndexPredicate::IsNull(name)),
        };
        assert_eq!(
            rejected(&[index("bad name")]),
            SchemaError::InvalidIdentifier("bad name")
        );
        let items = Table::new("items").add("sku", Text::new());
        assert_eq!(
            rejected(&[Change::CreateTable(items), index("retired")]),
            SchemaError::InvalidColumn("retired")
        );
    }

    #[test]
    fn checks_each_identifier_position_before_rendering() {
        let bad = "not a name";
        for change in [
            Change::CreateTable(Table::new(bad).add("id", Kind::Identity)),
            Change::AddColumn("items", Column::new(bad, Text::new())),
            Change::AddColumn(
                "items",
                Column::new("id", BigInt::new().references(bad, "id")),
            ),
            Change::AddColumn(
                "items",
                Column::new("id", BigInt::new().references("groups", bad)),
            ),
            Change::Index {
                name: bad,
                table: "items",
                columns: &["id"],
                unique: true,
                predicate: None,
            },
        ] {
            assert_eq!(rejected(&[change]), SchemaError::InvalidIdentifier(bad));
        }
        assert_eq!(rejected(&[]), SchemaError::Empty);
        assert_eq!(rejected(&[Change::Sql("\0")]), SchemaError::InvalidSql);
    }

    #[test]
    fn impossible_defaults_and_checks_are_local_errors() {
        for kind in [
            Kind::Text(Text::new().one_of(&[])),
            Kind::Text(Text::new().one_of(&["a", "a"])),
            Kind::Text(Text::new().one_of(&["a"]).default_value("b")),
            Kind::Text(Text::new().default_value("a\0b")),
            Kind::Text(Text::new().printable(2).default_value("   ")),
            Kind::Text(Text::new().printable(2).one_of(&["abc"])),
            Kind::BigInt(BigInt::new().positive().default_value(0)),
        ] {
            assert_eq!(
                rejected(&[Change::AddColumn("items", Column::new("field", kind))]),
                SchemaError::InvalidColumn("field")
            );
        }
    }

    #[test]
    fn primary_keys_must_exist_be_required_and_be_unambiguous() {
        for table in [
            Table::new("items")
                .add("id", Kind::Identity)
                .primary_key(&["id"]),
            Table::new("items")
                .add("id", BigInt::new())
                .primary_key(&["absent"]),
            Table::new("items")
                .column(Column::new("id", BigInt::new()).nullable())
                .primary_key(&["id"]),
        ] {
            assert_eq!(
                rejected(&[Change::CreateTable(table)]),
                SchemaError::InvalidKey("items")
            );
        }
        assert_eq!(
            rejected(&[
                Change::CreateTable(Table::new("items").add("id", Kind::Identity)),
                Change::AddColumn("items", Column::new("other", Kind::Identity)),
            ]),
            SchemaError::InvalidKey("items")
        );
    }

    #[test]
    fn checks_known_columns_in_declaration_order() {
        let create = || Change::CreateTable(Table::new("items").add("label", Text::new()));
        let index = || Change::Index {
            name: "by_id",
            table: "items",
            columns: &["id"],
            unique: false,
            predicate: None,
        };
        assert_eq!(
            rejected(&[create(), index()]),
            SchemaError::InvalidKey("items")
        );
        assert_eq!(
            rejected(&[create(), create()]),
            SchemaError::Duplicate("items")
        );
        assert_eq!(
            rejected(&[
                create(),
                Change::AddColumn("items", Column::new("label", Text::new()))
            ]),
            SchemaError::Duplicate("label")
        );
        assert_eq!(
            rejected(&[
                create(),
                Change::AddColumn(
                    "other",
                    Column::new("item_id", BigInt::new().references("items", "label"))
                )
            ]),
            SchemaError::InvalidKey("items")
        );
        assert!(validate(&[
            create(),
            Change::AddColumn("items", Column::new("id", Kind::Identity)),
            index()
        ])
        .is_ok());
        // Only references to tables outside this version can resolve in prior history.
        assert_eq!(
            rejected(&[index(), create()]),
            SchemaError::TableNotCreated("items")
        );
        assert!(validate(&[
            Change::AddColumn("items", Column::new("other", Text::new())),
            create()
        ])
        .is_err());
        assert!(validate(&[
            Change::CreateTable(
                Table::new("orders").add("item_id", BigInt::new().references("items", "id"))
            ),
            Change::CreateTable(Table::new("items").add("id", Kind::Identity))
        ])
        .is_err());
        // The table could have come from a prior version.
        assert!(validate(&[index()]).is_ok());
    }
}
