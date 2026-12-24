//! Version-local facts only. Prior versions and raw SQL are checked by the database.
use super::super::{Jsonb, PgArray};
use super::*;

struct Field {
    name: Name,
    declaration: Option<Kind>,
    storage: Option<ColumnType>,
    primary: bool,
}

impl Field {
    fn default(&self, value: DefaultValue) -> Result<(), SchemaError> {
        let invalid = SchemaError::InvalidColumn(self.name);
        let compatible = match value {
            DefaultValue::Text(text) => {
                if text.as_bytes().contains(&0) {
                    return Err(invalid);
                }
                if let Some(Kind::Text(options)) = self.declaration {
                    column(&Column::new(self.name, options.default_value(text)))?;
                }
                self.storage.is_none_or(|ty| ty == ColumnType::Text)
            }
            DefaultValue::BigInt(n) => {
                if let Some(Kind::BigInt(options)) = self.declaration {
                    column(&Column::new(self.name, options.default_value(n)))?;
                }
                match self.storage {
                    None | Some(ColumnType::BigInt | ColumnType::Decimal) => true,
                    Some(ColumnType::FixedDecimal { precision, scale }) => {
                        super::super::Decimal::parse(n.to_string().as_bytes())
                            .is_some_and(|value| value.fits(precision, scale))
                    }
                    _ => false,
                }
            }
            DefaultValue::Decimal(text) => {
                let n = super::super::Decimal::parse(text.as_bytes())
                    .ok_or(SchemaError::InvalidColumn(self.name))?;
                match self.storage {
                    None | Some(ColumnType::Decimal) => true,
                    Some(ColumnType::FixedDecimal { precision, scale }) => n.fits(precision, scale),
                    _ => false,
                }
            }
            DefaultValue::Jsonb(text) => {
                Jsonb::parse(text.as_bytes()).map_err(|_| SchemaError::InvalidColumn(self.name))?;
                self.storage.is_none_or(|ty| ty == ColumnType::Jsonb)
            }
            DefaultValue::EmptyArray(element) => self
                .storage
                .is_none_or(|ty| ty == ColumnType::Array(element)),
            DefaultValue::TextArray(values) => {
                PgArray::from_values(values.iter().map(|s| (*s).to_owned()).collect())
                    .map_err(|_| SchemaError::InvalidColumn(self.name))?;
                self.storage
                    .is_none_or(|ty| ty == ColumnType::Array(ArrayType::Text))
            }
            DefaultValue::BigIntArray(values) => {
                PgArray::from_values(values.to_vec())
                    .map_err(|_| SchemaError::InvalidColumn(self.name))?;
                self.storage
                    .is_none_or(|ty| ty == ColumnType::Array(ArrayType::BigInt))
            }
            DefaultValue::Boolean(_) => self.storage.is_none_or(|ty| ty == ColumnType::Boolean),
            DefaultValue::RandomUuid => self.storage.is_none_or(|ty| ty == ColumnType::Uuid),
            DefaultValue::StatementTimestamp | DefaultValue::CurrentTimestamp => self
                .storage
                .is_none_or(|ty| matches!(ty, ColumnType::Timestamp | ColumnType::LocalTimestamp)),
        };
        if !compatible || matches!(self.declaration, Some(Kind::Identity)) {
            return Err(invalid);
        }
        Ok(())
    }

    fn alter(&mut self, table: Name, action: AlterColumn) -> Result<(), SchemaError> {
        match action {
            AlterColumn::SetDefault(value) => self.default(value)?,
            AlterColumn::DropDefault if matches!(self.declaration, Some(Kind::Identity)) => {
                return Err(SchemaError::InvalidColumn(self.name))
            }
            AlterColumn::DropNotNull if self.primary => return Err(SchemaError::InvalidKey(table)),
            AlterColumn::Type(ty) => {
                if let ColumnType::FixedDecimal { precision, scale } = ty {
                    column(&Column::new(
                        self.name,
                        Kind::FixedDecimal { precision, scale },
                    ))?;
                }
                if matches!(self.declaration, Some(Kind::Identity)) && ty != ColumnType::BigInt {
                    return Err(SchemaError::InvalidColumn(self.name));
                }
                self.storage = Some(ty);
            }
            _ => {}
        }
        Ok(())
    }
}

fn numeric(ty: ColumnType) -> bool {
    matches!(
        ty,
        ColumnType::BigInt | ColumnType::Decimal | ColumnType::FixedDecimal { .. }
    )
}

struct Constraint {
    indexed: bool,
    name: Name,
    dependencies: Vec<Name>,
}

struct Relation {
    constraints: Vec<Constraint>,
    dropped_constraints: Vec<Name>,
    name: Name,
    complete: bool,
    fields: Vec<Field>,
    removed: Vec<Name>,
}

impl Relation {
    fn new(name: Name, complete: bool) -> Self {
        Self {
            name,
            complete,
            fields: vec![],
            constraints: vec![],
            dropped_constraints: vec![],
            removed: vec![],
        }
    }

    // An inherited table may contain an as-yet unseen column. Remember it
    // once referenced, so a later rename or drop invalidates its old name.
    fn field(&mut self, name: Name) -> Result<&mut Field, SchemaError> {
        identifier(name)?;
        if let Some(index) = self.fields.iter().position(|f| f.name == name) {
            return Ok(&mut self.fields[index]);
        }
        if self.complete || self.removed.contains(&name) {
            return Err(SchemaError::InvalidColumn(name));
        }
        self.fields.push(Field {
            name,
            declaration: None,
            storage: None,
            primary: false,
        });
        Ok(self.fields.last_mut().unwrap())
    }

    fn constraint(
        &mut self,
        name: Name,
        dependencies: Vec<Name>,
        indexed: bool,
    ) -> Result<(), SchemaError> {
        identifier(name)?;
        if self.constraints.iter().any(|c| c.name == name) {
            return Err(SchemaError::Duplicate(name));
        }
        self.dropped_constraints.retain(|old| *old != name);
        self.constraints.push(Constraint {
            name,
            dependencies,
            indexed,
        });
        Ok(())
    }

    fn range(&mut self, name: Name) -> Result<(), SchemaError> {
        if self
            .field(name)?
            .storage
            .is_some_and(|ty| !matches!(ty, ColumnType::Range(_)))
        {
            return Err(SchemaError::InvalidColumn(name));
        }
        Ok(())
    }

    fn available(&mut self, name: Name) -> Result<(), SchemaError> {
        identifier(name)?;
        if self.fields.iter().any(|f| f.name == name) {
            return Err(SchemaError::Duplicate(name));
        }
        self.removed.retain(|old| *old != name);
        Ok(())
    }

    fn add(&mut self, c: &Column) -> Result<(), SchemaError> {
        column(c)?;
        self.available(c.name)?;
        let primary = matches!(c.kind, Kind::Identity);
        if primary && self.fields.iter().any(|f| f.primary) {
            return Err(SchemaError::InvalidKey(self.name));
        }
        let field = Field {
            name: c.name,
            declaration: Some(c.kind),
            storage: Some(c.kind.column_type()),
            primary,
        };
        if let Some(value) = c.default {
            match c.kind {
                Kind::Text(Text {
                    default: Some(_), ..
                })
                | Kind::BigInt(BigInt {
                    default: Some(_), ..
                })
                | Kind::Boolean(Some(_))
                | Kind::Uuid(Uuid {
                    default_random: true,
                    ..
                })
                | Kind::Timestamp { default_now: true }
                | Kind::StatementTimestamp => return Err(SchemaError::InvalidColumn(c.name)),
                _ => field.default(value)?,
            }
        }
        self.fields.push(field);
        Ok(())
    }
}

struct TrackedIndex {
    name: Name,
    table: Option<Name>,
    // PostgreSQL drops local indexes that use a dropped column, including
    // expression keys and predicate-only dependencies.
    dependencies: Vec<Name>,
}

#[derive(Default)]
struct Catalog {
    declared: Vec<Name>,
    tables: Vec<Relation>,
    indexes: Vec<TrackedIndex>,
    // Extension names are database-wide and independent of relation names.
    extensions: Vec<(Name, bool)>,
    removed: Vec<Name>,
}

impl Catalog {
    fn available(&mut self, name: Name) -> Result<(), SchemaError> {
        identifier(name)?;
        if self.tables.iter().any(|t| t.name == name) || self.indexes.iter().any(|i| i.name == name)
        {
            return Err(SchemaError::Duplicate(name));
        }
        self.removed.retain(|old| *old != name);
        Ok(())
    }

    fn table(&mut self, name: Name) -> Result<&mut Relation, SchemaError> {
        identifier(name)?;
        if let Some(index) = self.tables.iter().position(|t| t.name == name) {
            return Ok(&mut self.tables[index]);
        }
        if self.declared.contains(&name)
            || self.removed.contains(&name)
            || self.indexes.iter().any(|i| i.name == name)
        {
            return Err(SchemaError::TableNotCreated(name));
        }
        self.tables.push(Relation::new(name, false));
        Ok(self.tables.last_mut().unwrap())
    }

    fn reference(&mut self, c: &Column) -> Result<(), SchemaError> {
        if let Some((table, name)) = reference(c.kind) {
            let target = self
                .table(table)?
                .field(name)
                .map_err(|_| SchemaError::InvalidKey(table))?;
            if target.storage.is_some_and(|ty| ty != c.kind.column_type()) {
                return Err(SchemaError::InvalidKey(table));
            }
        }
        Ok(())
    }

    fn add_foreign_key(&mut self, fk: &ForeignKey) -> Result<(), SchemaError> {
        identifier(fk.name)?;
        let (mut local, remote): (Vec<_>, Vec<_>) = fk.columns.iter().copied().unzip();
        key(fk.table, &local)?;
        key(fk.parent, &remote)?;
        for &(child, parent) in fk.columns {
            let from = self.table(fk.table)?.field(child)?.storage;
            let to = self.table(fk.parent)?.field(parent)?.storage;
            if let (Some(a), Some(b)) = (from, to) {
                if a != b
                    && !matches!(
                        (a, b),
                        (
                            ColumnType::Decimal | ColumnType::FixedDecimal { .. },
                            ColumnType::Decimal | ColumnType::FixedDecimal { .. }
                        )
                    )
                {
                    return Err(SchemaError::InvalidKey(fk.table));
                }
            }
        }
        if fk.table == fk.parent {
            local.extend(remote);
        }
        self.table(fk.table)?.constraint(fk.name, local, false)
    }

    fn add_check(&mut self, check: &Check) -> Result<(), SchemaError> {
        let table = self.table(check.table)?;
        let dependencies = match check.expression {
            CheckExpr::Columns(left, _, right) => {
                let a = table.field(left)?.storage;
                let b = table.field(right)?.storage;
                if let (Some(a), Some(b)) = (a, b) {
                    if a != b && !(numeric(a) && numeric(b)) {
                        return Err(SchemaError::InvalidColumn(right));
                    }
                }
                vec![left, right]
            }
            CheckExpr::Integer(name, _, _) => {
                if table.field(name)?.storage.is_some_and(|ty| !numeric(ty)) {
                    return Err(SchemaError::InvalidColumn(name));
                }
                vec![name]
            }
            CheckExpr::Text(name, _, text) => {
                if table
                    .field(name)?
                    .storage
                    .is_some_and(|ty| ty != ColumnType::Text)
                    || text.as_bytes().contains(&0)
                {
                    return Err(SchemaError::InvalidColumn(name));
                }
                vec![name]
            }
            CheckExpr::NonEmptyRange(name) => {
                table.range(name)?;
                vec![name]
            }
            CheckExpr::IsNotNull(name) => {
                table.field(name)?;
                vec![name]
            }
        };
        table.constraint(check.name, dependencies, false)
    }

    fn indexed_constraint(
        &mut self,
        name: Name,
        table: Name,
        columns: &[Name],
        predicate: Option<IndexPredicate>,
    ) -> Result<(), SchemaError> {
        self.index(name, table, columns, &[], predicate)?;
        let mut dependencies = columns.to_vec();
        if let Some(test) = predicate {
            dependencies.push(test.column());
        }
        self.table(table)?.constraint(name, dependencies, true)
    }

    fn add_exclusion(&mut self, rule: &Exclusion) -> Result<(), SchemaError> {
        let columns: Vec<_> = rule.keys.iter().map(|k| k.column()).collect();
        self.indexed_constraint(rule.name, rule.table, &columns, rule.predicate)?;
        for key in rule.keys {
            if let Exclude::Overlaps(name) = key {
                if rule.method != ExclusionMethod::Gist {
                    return Err(SchemaError::InvalidKey(rule.table));
                }
                self.table(rule.table)?.range(name)?;
            }
        }
        Ok(())
    }

    fn create(&mut self, table: &Table) -> Result<(), SchemaError> {
        self.available(table.name)?;
        if table.columns.is_empty() {
            return Err(SchemaError::Empty);
        }
        let mut relation = Relation::new(table.name, true);
        for c in &table.columns {
            relation.add(c)?;
        }
        if let Some(names) = table.primary_key {
            key(table.name, names)?;
            if relation.fields.iter().any(|f| f.primary) {
                return Err(SchemaError::InvalidKey(table.name));
            }
            for name in names {
                if !table.columns.iter().any(|c| c.name == *name && !c.nullable) {
                    return Err(SchemaError::InvalidKey(table.name));
                }
                relation.field(name)?.primary = true;
            }
        }
        self.tables.push(relation);
        for c in &table.columns {
            self.reference(c)?;
        }
        Ok(())
    }

    fn index(
        &mut self,
        name: Name,
        table: Name,
        columns: &[Name],
        include: &[Name],
        predicate: Option<IndexPredicate>,
    ) -> Result<(), SchemaError> {
        if name == table {
            return Err(SchemaError::Duplicate(name));
        }
        self.available(name)?;
        let source = self.table(table)?;
        key(table, columns)?;
        let mut dependencies = columns.to_vec();
        for col in columns {
            source
                .field(col)
                .map_err(|_| SchemaError::InvalidKey(table))?;
        }
        for name in include {
            source.field(name)?;
            dependencies.push(name);
        }
        if let Some(test) = predicate {
            source.field(test.column())?;
            dependencies.push(test.column());
        }
        self.indexes.push(TrackedIndex {
            name,
            table: Some(table),
            dependencies,
        });
        Ok(())
    }

    fn index_key(
        &mut self,
        table: Name,
        term: IndexTerm,
        method: IndexMethod,
    ) -> Result<(), SchemaError> {
        let field = term.key.column();
        let storage = self.table(table)?.field(field)?.storage;
        let ty = match term.key {
            IndexKey::Lower(_) => {
                if storage.is_some_and(|ty| ty != ColumnType::Text) {
                    return Err(SchemaError::InvalidColumn(field));
                }
                ColumnType::Text
            }
            IndexKey::Column(_) => match storage {
                Some(ty) => ty,
                // An earlier version or trusted SQL supplied the type.
                None => return Ok(()),
            },
        };
        let supported = match term.opclass {
            Some(
                OperatorClass::TextPattern | OperatorClass::GinTrgm(_) | OperatorClass::GistTrgm(_),
            ) => ty == ColumnType::Text,
            Some(OperatorClass::JsonbPath) => ty == ColumnType::Jsonb,
            Some(OperatorClass::Named { .. }) => true,
            // Default operator classes for built-in column types on PostgreSQL 16.
            None => match method {
                IndexMethod::BTree | IndexMethod::Hash => true,
                IndexMethod::Gin => matches!(ty, ColumnType::Array(_) | ColumnType::Jsonb),
                IndexMethod::Gist => matches!(ty, ColumnType::Range(_)),
                IndexMethod::SpGist => matches!(ty, ColumnType::Range(_) | ColumnType::Text),
                IndexMethod::Brin => !matches!(
                    ty,
                    ColumnType::Boolean | ColumnType::Jsonb | ColumnType::Array(_)
                ),
            },
        };
        if supported {
            Ok(())
        } else {
            Err(SchemaError::InvalidColumn(field))
        }
    }

    fn change_index(&mut self, name: Name, to: Option<Name>) -> Result<(), SchemaError> {
        identifier(name)?;
        if self.removed.contains(&name) || self.tables.iter().any(|t| t.name == name) {
            return Err(SchemaError::InvalidIndex(name));
        }
        // PostgreSQL renames the owning constraint along with its index.
        // To remove such an index the caller must drop the constraint.
        for table in &mut self.tables {
            if let Some(pos) = table
                .constraints
                .iter()
                .position(|c| c.indexed && c.name == name)
            {
                let new = to.ok_or(SchemaError::InvalidIndex(name))?;
                if table.constraints.iter().any(|c| c.name == new) {
                    return Err(SchemaError::Duplicate(new));
                }
                table.constraints[pos].name = new;
                table.dropped_constraints.retain(|old| *old != new);
                table.dropped_constraints.push(name);
                break;
            }
        }
        if let Some(new) = to {
            if new == name {
                return Err(SchemaError::Duplicate(new));
            }
            self.available(new)?;
            if let Some(index) = self.indexes.iter_mut().find(|i| i.name == name) {
                index.name = new;
            } else {
                self.indexes.push(TrackedIndex {
                    name: new,
                    table: None,
                    dependencies: vec![],
                });
            }
        } else {
            self.indexes.retain(|i| i.name != name);
        }
        self.removed.push(name);
        Ok(())
    }

    fn retire_indexes(&mut self, table: Name, column: Option<Name>) {
        self.indexes.retain(|index| {
            if index.table == Some(table)
                && column.is_none_or(|name| index.dependencies.contains(&name))
            {
                self.removed.push(index.name);
                false
            } else {
                true
            }
        });
    }

    fn apply(&mut self, change: &Change) -> Result<(), SchemaError> {
        match change {
            Change::CreateTable(table) => self.create(table)?,
            Change::AddCheck(check) => self.add_check(check)?,
            Change::AddUnique(rule) => {
                self.indexed_constraint(rule.name, rule.table, rule.columns, None)?
            }
            Change::AddExclusion(rule) => self.add_exclusion(rule)?,
            Change::AddForeignKey(fk) => self.add_foreign_key(fk)?,
            Change::ValidateConstraint(table, name) | Change::DropConstraint(table, name) => {
                identifier(name)?;
                let source = self.table(table)?;
                // A prior migration, raw SQL or a generated name can supply the constraint.
                let indexed = source
                    .constraints
                    .iter()
                    .any(|c| c.indexed && c.name == *name);
                if source.dropped_constraints.contains(name)
                    || (indexed && matches!(change, Change::ValidateConstraint(..)))
                {
                    return Err(SchemaError::InvalidConstraint(name));
                }
                if matches!(change, Change::DropConstraint(..)) {
                    source.constraints.retain(|c| c.name != *name);
                    source.dropped_constraints.push(name);
                    if indexed {
                        self.indexes.retain(|i| i.name != *name);
                        self.removed.push(name);
                    }
                }
            }
            Change::AddColumn(table, c) => {
                self.table(table)?.add(c)?;
                self.reference(c)?;
            }
            Change::RenameTable { from, to } => {
                self.table(from)?;
                self.available(to)?;
                self.table(from)?.name = to;
                for i in &mut self.indexes {
                    if i.table == Some(from) {
                        i.table = Some(to);
                    }
                }
                self.removed.push(from);
            }
            Change::RenameColumn { table, from, to } => {
                let source = self.table(table)?;
                source.field(from)?;
                source.available(to)?;
                source.field(from)?.name = to;
                source.removed.push(from);
                for constraint in &mut source.constraints {
                    for name in &mut constraint.dependencies {
                        if *name == *from {
                            *name = to;
                        }
                    }
                }
                for i in &mut self.indexes {
                    if i.table == Some(table) {
                        for name in &mut i.dependencies {
                            if *name == *from {
                                *name = to;
                            }
                        }
                    }
                }
            }
            Change::RenameIndex { from, to } => self.change_index(from, Some(to))?,
            Change::AlterColumn(table, name, action) => {
                self.table(table)?.field(name)?.alter(table, *action)?
            }
            Change::DropIndex(name) => self.change_index(name, None)?,
            Change::DropColumn(table, name) => {
                let source = self.table(table)?;
                if source.field(name)?.primary {
                    for f in &mut source.fields {
                        f.primary = false;
                    }
                }
                source.fields.retain(|f| f.name != *name);
                source.removed.push(name);
                source.constraints.retain(|c| {
                    if c.dependencies.contains(name) {
                        source.dropped_constraints.push(c.name);
                        false
                    } else {
                        true
                    }
                });
                self.retire_indexes(table, Some(name));
            }
            Change::DropTable(name) => {
                self.table(name)?;
                self.tables.retain(|t| t.name != *name);
                self.removed.push(name);
                self.retire_indexes(name, None);
            }
            Change::Index {
                name,
                table,
                columns,
                predicate,
                ..
            } => self.index(name, table, columns, &[], *predicate)?,
            Change::ExpressionIndex {
                name,
                table,
                keys,
                predicate,
                ..
            } => {
                let names: Vec<_> = keys.iter().map(|k| k.column()).collect();
                self.index(name, table, &names, &[], *predicate)?;
                for key in *keys {
                    self.index_key(table, (*key).into(), IndexMethod::BTree)?;
                }
            }
            Change::CreateIndex(index) => {
                index.validate_options()?;
                let names: Vec<_> = index.keys.iter().map(|term| term.key.column()).collect();
                self.index(
                    index.name,
                    index.table,
                    &names,
                    index.include,
                    index.predicate,
                )?;
                for term in &index.keys {
                    self.index_key(index.table, *term, index.method)?;
                }
            }
            Change::CreateExtension(name)
            | Change::CreateExtensionAt { name, .. }
            | Change::UpdateExtension { name, .. }
            | Change::DropExtension(name) => {
                // Quoted extension names can also contain hyphens, as in uuid-ossp.
                if name.len() > 63 || name.split('-').any(|part| identifier(part).is_err()) {
                    return Err(SchemaError::InvalidIdentifier(name));
                }
                if let Change::CreateExtensionAt { version, .. }
                | Change::UpdateExtension { to: version, .. } = change
                {
                    // PostgreSQL uses version labels as components of script filenames.
                    if version.is_empty()
                        || version.starts_with('-')
                        || version.ends_with('-')
                        || version.contains("--")
                        || version.contains(['/', '\\'])
                        || version.chars().any(char::is_control)
                    {
                        return Err(SchemaError::InvalidExtensionVersion(name));
                    }
                }
                let present = !matches!(change, Change::DropExtension(_));
                if let Some((_, installed)) = self.extensions.iter_mut().find(|(n, _)| n == name) {
                    if matches!(change, Change::UpdateExtension { .. }) {
                        if !*installed {
                            return Err(SchemaError::ExtensionNotInstalled(name));
                        }
                    } else if *installed == present {
                        return Err(SchemaError::Duplicate(name));
                    }
                    *installed = present;
                } else {
                    // A first update can refer to an installation in a prior migration.
                    self.extensions.push((name, present));
                }
            }
            Change::Sql(sql) => {
                if sql.trim().is_empty() || sql.as_bytes().contains(&0) {
                    return Err(SchemaError::InvalidSql);
                }
            }
        }
        Ok(())
    }
}

pub(in super::super) fn validate(changes: &[Change]) -> Result<Schema<'_>, SchemaError> {
    if changes.is_empty() {
        return Err(SchemaError::Empty);
    }
    let mut catalog = Catalog::default();
    // A later CREATE normally rules out an inherited table. A preceding
    // rename or drop can deliberately free an inherited name for reuse.
    let mut released = Vec::new();
    for change in changes {
        match change {
            Change::DropTable(name) | Change::RenameTable { from: name, .. } => {
                released.push(*name)
            }
            Change::CreateTable(table) if !released.contains(&table.name) => {
                catalog.declared.push(table.name)
            }
            _ => {}
        }
    }
    for change in changes {
        catalog.apply(change)?;
    }
    Ok(Schema(changes))
}
