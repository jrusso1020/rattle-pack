use crate::Connection;
use pack_db::*;
use std::{cell::Cell, rc::Rc};
/// File-backed database; the application file is exposed as the shared `public` namespace.
/// Every operation owns one connection, so failed cleanup cannot return it to a pool.
pub struct Sqlite {
    path: String,
}
pub struct SqliteSession {
    connection: Connection,
    finished: bool,
    marks: usize,
    poisoned: Rc<Cell<bool>>,
    scopes: Rc<Cell<usize>>,
}
impl Sqlite {
    pub fn open(path: impl Into<String>) -> Result<Self, String> {
        let db = Self { path: path.into() };
        if db.path.is_empty()
            || db.path == ":memory:"
            || db.path.starts_with("file:")
            || db.path.contains('\0')
        {
            return Err("plain persistent file path required".into());
        }
        db.connect()?;
        Ok(db)
    }
    fn connect(&self) -> Result<Connection, String> {
        let c = Connection::open(":memory:")?;
        c.query(
            "ATTACH DATABASE ?1 AS public",
            &[Some(self.path.as_bytes())],
            0,
        )?;
        Ok(c)
    }
}
impl Database for Sqlite {
    type Error = String;
    type Tx = SqliteSession;
    fn dialect(&self) -> Dialect {
        Dialect::Sqlite
    }
    fn select(&self, s: &str, p: &[&[u8]], m: usize) -> Result<RawRows, String> {
        self.connect()?
            .query(s, &p.iter().map(|v| Some(*v)).collect::<Vec<_>>(), m)
    }
    fn begin(&self) -> Result<Self::Tx, String> {
        let c = self.connect()?;
        c.execute("BEGIN IMMEDIATE")?;
        Ok(SqliteSession {
            connection: c,
            finished: false,
            marks: 0,
            poisoned: Rc::new(Cell::new(false)),
            scopes: Rc::new(Cell::new(0)),
        })
    }
}
impl SqliteSession {
    fn run<T>(
        &mut self,
        operation: impl FnOnce(&Connection) -> Result<T, String>,
    ) -> Result<T, String> {
        self.connection
            .transaction_operation(&self.poisoned, operation)
    }
    fn control(&mut self, sql: &str) -> Result<(), String> {
        self.run(|connection| connection.execute(sql))
    }
}
impl Session for SqliteSession {
    type Error = String;
    fn dialect(&self) -> Dialect {
        Dialect::Sqlite
    }
    fn query(&mut self, s: &'static str, p: &[&[u8]], m: usize) -> Result<RawRows, String> {
        self.select(s, p, m)
    }
    fn select(&mut self, s: &str, p: &[&[u8]], m: usize) -> Result<RawRows, String> {
        self.run(|connection| {
            connection.guarded_query(s, &p.iter().map(|v| Some(*v)).collect::<Vec<_>>(), m)
        })
    }
    fn commit(mut self) -> Result<(), String> {
        if self.scopes.get() != 0 {
            self.poisoned.set(true);
            return Err(String::from("cannot commit during a savepoint callback"));
        }
        self.connection.transaction_check(&self.poisoned)?;
        self.connection.execute("COMMIT")?;
        self.finished = true;
        Ok(())
    }
    fn rollback(mut self) -> Result<(), String> {
        if self.connection.in_transaction() {
            self.connection.execute("ROLLBACK")?;
        }
        self.finished = true;
        Ok(())
    }
}
impl Drop for SqliteSession {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.connection.execute("ROLLBACK");
        }
    }
}
impl WriteSession for SqliteSession {
    fn execute_write(&mut self, s: &WriteStatement) -> Result<RawRows, String> {
        if !s.supports_dialect(pack_db::Dialect::Sqlite) {
            return Err(String::from("unsupported Binary transport"));
        }
        self.run(|connection| {
            connection.query(
                s.sql(),
                &s.bindings()
                    .iter()
                    .map(|v| v.as_deref())
                    .collect::<Vec<_>>(),
                1,
            )
        })
    }
}
// A caught panic or incomplete control cleanup must not leave a committable session.
struct SavepointScope<'a> {
    session: &'a mut SqliteSession,
    released: bool,
    original_poison: Rc<Cell<bool>>,
    original_scopes: Rc<Cell<usize>>,
}
impl Drop for SavepointScope<'_> {
    fn drop(&mut self) {
        self.original_scopes
            .set(self.original_scopes.get().saturating_sub(1));
        if !self.released {
            self.original_poison.set(true);
            self.session.poisoned.set(true);
        }
    }
}
impl SavepointSession for SqliteSession {
    fn savepoint<T, E, F>(&mut self, op: F) -> Result<T, SavepointError<E, String>>
    where
        F: FnOnce(&mut Self) -> Result<T, E>,
    {
        self.connection
            .transaction_check(&self.poisoned)
            .map_err(SavepointError::Begin)?;
        let depth = self
            .scopes
            .get()
            .checked_add(1)
            .ok_or_else(|| SavepointError::Begin(String::from("savepoint depth overflow")))?;
        self.scopes.set(depth);
        let original_scopes = Rc::clone(&self.scopes);
        let original_poison = Rc::clone(&self.poisoned);
        let mut scope = SavepointScope {
            session: self,
            released: false,
            original_poison,
            original_scopes,
        };
        scope.session.marks = scope
            .session
            .marks
            .checked_add(1)
            .ok_or_else(|| SavepointError::Begin(String::from("savepoint counter overflow")))?;
        let name = format!("pack_mark_{}", scope.session.marks);
        scope
            .session
            .control(&format!("SAVEPOINT {name}"))
            .map_err(SavepointError::Begin)?;
        let operation = op(scope.session);
        if !Rc::ptr_eq(&scope.original_poison, &scope.session.poisoned) {
            return Err(SavepointError::Release {
                operation: operation.err(),
                release: Box::new(String::from("session replaced during savepoint callback")),
            });
        }
        let result = match operation {
            Ok(value) => Ok(value),
            Err(operation) => {
                if let Err(rollback) = scope.session.control(&format!("ROLLBACK TO {name}")) {
                    return Err(SavepointError::Rollback {
                        operation,
                        rollback: Box::new(rollback),
                    });
                }
                Err(operation)
            }
        };
        if let Err(release) = scope.session.control(&format!("RELEASE {name}")) {
            return Err(SavepointError::Release {
                operation: result.err(),
                release: Box::new(release),
            });
        }
        scope.released = true;
        result.map_err(SavepointError::Operation)
    }
}
use pack_model::migration::{Applied, MigrationSession};
impl MigrationSession for SqliteSession {
    fn lock_migrations(&mut self) -> Result<(), String> {
        self.connection.transaction_check(&self.poisoned)
    } // BEGIN IMMEDIATE already owns the writer reservation.
    fn history_after(&mut self, v: usize) -> Result<Vec<Applied>, String> {
        self.run(|connection| {
            if connection.query("SELECT name FROM public.sqlite_master WHERE name='pack_migrations'", &[], 1)?.is_empty() {
                return Ok(vec![]);
            }
            let version = v.to_string();
            let rows = connection.query("SELECT version,name,sql FROM public.pack_migrations WHERE version>?1 ORDER BY version LIMIT 128", &[Some(version.as_bytes())], 128)?;
            rows.into_iter().map(|row| {
                if row.len() != 3 { return Err(String::from("ledger row shape")); }
                Ok(Applied {
                    version: std::str::from_utf8(row[0].as_deref().ok_or("null version")?).map_err(|_|"version encoding")?.parse().map_err(|_|"version value")?,
                    name: row[1].clone().ok_or("null name")?,
                    sql: row[2].clone().ok_or("null sql")?,
                })
            }).collect()
        })
    }
    fn prepare_migrations(&mut self) -> Result<(), String> {
        self.control("CREATE TABLE IF NOT EXISTS public.pack_migrations(version INTEGER PRIMARY KEY,name TEXT NOT NULL,sql TEXT NOT NULL)")
    }
    fn install(&mut self, m: &Migration) -> Result<(), String> {
        self.run(|connection| connection.script(m.sql()))?;
        let v = m.version.to_string();
        self.run(|connection| {
            connection.query(
                "INSERT INTO public.pack_migrations VALUES(?1,?2,?3)",
                &[
                    Some(v.as_bytes()),
                    Some(m.name.as_bytes()),
                    Some(m.sql().as_bytes()),
                ],
                0,
            )
        })?;
        Ok(())
    }
}

/// Explicit plain typed inserts; legacy Database dispatch stays unchanged.
pub struct TypedSqlite {
    database: Sqlite,
}
impl Sqlite {
    pub fn typed(&self) -> TypedSqlite {
        TypedSqlite {
            database: Sqlite {
                path: self.path.clone(),
            },
        }
    }
}
impl TypedSqlite {
    pub fn open(path: impl Into<String>) -> Result<Self, String> {
        Ok(Self {
            database: Sqlite::open(path)?,
        })
    }
    pub fn insert<M: Model>(&self, change: Insert<M>) -> Result<M, String> {
        self.insert_on(change, None)
    }
    fn insert_on<M: Model>(
        &self,
        change: Insert<M>,
        provided: Option<&Connection>,
    ) -> Result<M, String> {
        let statement = change.statement().map_err(|e| format!("{e:?}"))?;
        let d = statement
            .descriptor()
            .ok_or("unsupported typed insert options")?;
        if d.schema != "public"
            || d.increment.is_some()
            || !d.equalities.is_empty()
            || !d.transport_equalities.is_empty()
            || d.kind != WriteKind::Insert
            || d.transport_assignments.is_empty()
            || d.transport_assignments.len() != d.assignments.len()
            || d.columns.len() != d.result_formats.len()
        {
            return Err("unsupported typed insert structure".into());
        }
        let mut values = Vec::new();
        let mut names = Vec::new();
        let mut slots = Vec::new();
        for ((name, value), (legacy_name, legacy)) in
            d.transport_assignments.iter().zip(&d.assignments)
        {
            if name != legacy_name
                || value
                    .clone()
                    .into_text(TextEncoding::PostgresBinaryHex)
                    .map_err(|_| "invalid typed assignment")?
                    != *legacy
            {
                return Err("invalid typed assignment".into());
            }
            names.push(format!("\"{name}\""));
            match value {
                TransportValue::Text(None) | TransportValue::Binary(None) => {
                    slots.push("NULL".to_string())
                }
                _ => {
                    values.push(value.clone());
                    slots.push(format!("?{}", values.len()));
                }
            }
        }
        let columns = d
            .columns
            .iter()
            .map(|n| format!("\"{n}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "INSERT INTO \"{}\".\"{}\" ({}) VALUES ({}) RETURNING {columns}",
            d.schema,
            d.table,
            names.join(", "),
            slots.join(", ")
        );
        let owned;
        let c = match provided {
            Some(c) => c,
            None => {
                owned = self.database.connect()?;
                &owned
            }
        };
        if provided.is_none() {
            c.execute("BEGIN IMMEDIATE")?;
        }
        let result = (|| {
            let rows = c.typed_query(&sql, &values, &d.result_formats, 1)?;
            if rows.len() != 1 {
                return Err("typed insert cardinality".into());
            }
            M::from_row(&rows[0]).map_err(|e| format!("{e:?}"))
        })();
        if provided.is_some() {
            return result;
        }
        match result {
            Ok(model) => {
                c.execute("COMMIT")?;
                Ok(model)
            }
            Err(e) => {
                let _ = c.execute("ROLLBACK");
                Err(e)
            }
        }
    }
}

impl TypedSqlite {
    /// Explicit single-model read by a non-Binary mapped key. Duplicates fail closed.
    pub fn find<M: Model, T: BindValue>(
        &self,
        table: Table<M>,
        key: Column<M, T>,
        value: &T,
    ) -> Result<Option<M>, String> {
        self.find_on(table, key, value, None)
    }
    fn find_on<M: Model, T: BindValue>(
        &self,
        table: Table<M>,
        key: Column<M, T>,
        value: &T,
        provided: Option<&Connection>,
    ) -> Result<Option<M>, String> {
        let (schema, name, columns, key_name) = table
            .key_read_metadata(&key)
            .map_err(|e| format!("{e:?}"))?;
        if schema != "public" {
            return Err("unsupported read schema".into());
        }
        let mut check = Select::new(table, PageLimit::new(2).unwrap());
        check.eq(&key, value).map_err(|e| format!("{e:?}"))?;
        let typed = value.to_transport_value();
        if !matches!(typed, TransportValue::Text(Some(_))) {
            return Err("unsupported key transport".into());
        }
        if typed
            .clone()
            .into_text(TextEncoding::TextOnly)
            .map_err(|_| "invalid key transport")?
            != Some(value.to_bind_bytes())
        {
            return Err("invalid key transport".into());
        }
        let names = columns
            .iter()
            .map(|n| format!("\"{n}\""))
            .collect::<Vec<_>>()
            .join(",");
        let sql =
            format!("SELECT {names} FROM \"{schema}\".\"{name}\" WHERE \"{key_name}\"=?1 LIMIT 2");
        let formats = columns
            .iter()
            .map(|n| M::field_transport_kind(n))
            .collect::<Vec<_>>();
        let owned;
        let c = match provided {
            Some(c) => c,
            None => {
                owned = self.database.connect()?;
                &owned
            }
        };
        let mut rows = c.typed_query(&sql, &[typed], &formats, 2)?;
        if rows.len() > 1 {
            return Err("multiple models for key".into());
        }
        match rows.pop() {
            None => Ok(None),
            Some(row) => M::from_row(&row).map(Some).map_err(|e| format!("{e:?}")),
        }
    }
}

impl TypedSqlite {
    pub fn update_with_key<M: Entity>(
        &self,
        change: Update<M>,
        key: Column<M, Id>,
    ) -> Result<Option<M>, String> {
        self.update_on(change, key, None)
    }
    fn update_on<M: Entity>(
        &self,
        change: Update<M>,
        key: Column<M, Id>,
        provided: Option<&Connection>,
    ) -> Result<Option<M>, String> {
        let table = M::table().map_err(|e| format!("{e:?}"))?;
        let (schema, name, columns, key_name) = table
            .key_read_metadata(&key)
            .map_err(|e| format!("{e:?}"))?;
        let statement = change.statement().map_err(|e| format!("{e:?}"))?;
        let d = statement
            .descriptor()
            .ok_or("unsupported typed update options")?;
        if d.schema != "public"
            || d.increment.is_some()
            || d.equalities.len() != 1
            || d.transport_equalities.len() != 1
            || d.kind != WriteKind::Update
            || d.transport_assignments.is_empty()
            || d.transport_assignments.len() != d.assignments.len()
            || d.columns.len() != d.result_formats.len()
        {
            return Err("unsupported typed update structure".into());
        }
        if schema != "public"
            || key_name != "id"
            || d.schema != schema
            || d.table != name
            || d.columns != columns
        {
            return Err("unsupported update key".into());
        }
        let ((scope, id), (typed_scope, typed_id)) = (&d.equalities[0], &d.transport_equalities[0]);
        if *scope != key_name
            || scope != typed_scope
            || !matches!(typed_id,TransportValue::Text(Some(bytes)) if bytes==id)
            || Id::parse(id).map(|v| v.to_bind_bytes()) != Some(id.clone())
        {
            return Err("explicit canonical Id scope required".into());
        }
        let mut values = Vec::new();
        let mut names = Vec::new();
        let mut slots = Vec::new();
        for ((name, value), (legacy_name, legacy)) in
            d.transport_assignments.iter().zip(&d.assignments)
        {
            if name != legacy_name
                || value
                    .clone()
                    .into_text(TextEncoding::PostgresBinaryHex)
                    .map_err(|_| "invalid typed assignment")?
                    != *legacy
            {
                return Err("invalid typed assignment".into());
            }
            if *name == key_name {
                return Err("key mutation unsupported".into());
            }
            names.push(format!("\"{name}\""));
            match value {
                TransportValue::Text(None) | TransportValue::Binary(None) => {
                    slots.push("NULL".to_string())
                }
                _ => {
                    values.push(value.clone());
                    slots.push(format!("?{}", values.len()));
                }
            }
        }
        let columns = d
            .columns
            .iter()
            .map(|n| format!("\"{n}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let setters = names
            .iter()
            .zip(&slots)
            .map(|(n, v)| format!("{n}={v}"))
            .collect::<Vec<_>>()
            .join(",");
        values.push(TransportValue::Text(Some(id.clone())));
        let sql = format!(
            "UPDATE \"{}\".\"{}\" SET {setters} WHERE \"{key_name}\"=?{} RETURNING {columns}",
            d.schema,
            d.table,
            values.len()
        );
        let owned;
        let c = match provided {
            Some(c) => c,
            None => {
                owned = self.database.connect()?;
                &owned
            }
        };
        if provided.is_none() {
            c.execute("BEGIN IMMEDIATE")?;
        }
        let result = (|| {
            let triggers = c.typed_query(
                "SELECT name FROM public.sqlite_schema WHERE type='trigger' AND tbl_name=?1 COLLATE NOCASE",
                &[TransportValue::Text(Some(d.table.as_bytes().to_vec()))],
                &[TransportKind::Text],
                1,
            )?;
            if !triggers.is_empty() {
                return Err("trigger-free table required".into());
            }
            let table_name = [TransportValue::Text(Some(d.table.as_bytes().to_vec()))];
            let primary = c.typed_query(
                "SELECT name,type,pk FROM pragma_table_info(?1,'public') WHERE pk>0",
                &table_name,
                &[
                    TransportKind::Text,
                    TransportKind::Text,
                    TransportKind::Text,
                ],
                2,
            )?;
            if primary.len() != 1
                || primary[0].len() != 3
                || !primary[0][0]
                    .as_ref()
                    .is_some_and(|v| v.eq_ignore_ascii_case(b"id"))
                || !primary[0][1]
                    .as_ref()
                    .is_some_and(|v| v.eq_ignore_ascii_case(b"INTEGER"))
                || primary[0][2].as_deref() != Some(b"1")
            {
                return Err("canonical INTEGER rowid key required".into());
            }
            let indexes = c.typed_query(
                "SELECT name FROM pragma_index_list(?1,'public') WHERE origin='pk'",
                &table_name,
                &[TransportKind::Text],
                1,
            )?;
            if !indexes.is_empty() {
                return Err("canonical INTEGER rowid key required".into());
            }
            let rows = c.typed_query(&sql, &values, &d.result_formats, 1)?;
            if rows.is_empty() {
                return Ok(None);
            }
            if rows.len() != 1 {
                return Err("typed update cardinality".into());
            }
            M::from_row(&rows[0])
                .map(Some)
                .map_err(|e| format!("{e:?}"))
        })();
        if provided.is_some() {
            return result;
        }
        match result {
            Ok(model) => {
                c.execute("COMMIT")?;
                Ok(model)
            }
            Err(e) => {
                let _ = c.execute("ROLLBACK");
                Err(e)
            }
        }
    }
}

/// One owned typed connection; no raw SQL, nesting or savepoints.
pub struct TypedSqliteTransaction {
    database: TypedSqlite,
    connection: Connection,
    poisoned: bool,
    finished: bool,
}
impl TypedSqlite {
    pub fn begin(&self) -> Result<TypedSqliteTransaction, String> {
        let connection = self.database.connect()?;
        connection.execute("BEGIN IMMEDIATE")?;
        Ok(TypedSqliteTransaction {
            database: TypedSqlite {
                database: Sqlite {
                    path: self.database.path.clone(),
                },
            },
            connection,
            poisoned: false,
            finished: false,
        })
    }
}
impl TypedSqliteTransaction {
    fn run<T>(
        &mut self,
        op: impl FnOnce(&TypedSqlite, &Connection) -> Result<T, String>,
    ) -> Result<T, String> {
        if self.poisoned || self.finished {
            return Err("typed transaction poisoned or finished".into());
        }
        self.poisoned = true;
        let result = op(&self.database, &self.connection);
        if result.is_ok() {
            self.poisoned = false;
        }
        result
    }
    pub fn insert<M: Model>(&mut self, change: Insert<M>) -> Result<M, String> {
        self.run(|db, c| db.insert_on(change, Some(c)))
    }
    pub fn update_with_key<M: Entity>(
        &mut self,
        change: Update<M>,
        key: Column<M, Id>,
    ) -> Result<Option<M>, String> {
        self.run(|db, c| db.update_on(change, key, Some(c)))
    }
    pub fn find<M: Model, T: BindValue>(
        &mut self,
        table: Table<M>,
        key: Column<M, T>,
        value: &T,
    ) -> Result<Option<M>, String> {
        self.run(|db, c| db.find_on(table, key, value, Some(c)))
    }
    pub fn commit(mut self) -> Result<(), String> {
        if self.poisoned {
            return Err("typed transaction poisoned".into());
        }
        self.connection.execute("COMMIT")?;
        self.finished = true;
        Ok(())
    }
    pub fn rollback(mut self) -> Result<(), String> {
        if self.connection.in_transaction() {
            self.connection.execute("ROLLBACK")?;
        }
        self.finished = true;
        Ok(())
    }
}
impl Drop for TypedSqliteTransaction {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.connection.execute("ROLLBACK");
        }
    }
}

impl BulkSession for SqliteSession {
    fn execute_bulk(&mut self, statement: &BulkStatement) -> Result<u64, String> {
        if !statement.supports_dialect(Dialect::Sqlite) {
            return Err("unsupported bulk shape or transport".into());
        }
        let descriptor = statement
            .insert_descriptor()
            .ok_or("plain bulk insert required")?;
        let width = descriptor.columns.len();
        if width == 0
            || descriptor.rows == 0
            || descriptor.rows.checked_mul(width) != Some(statement.bindings().len())
            || statement.bindings().len() > 16
        {
            return Err("bulk shape bound".into());
        }
        let columns = descriptor
            .columns
            .iter()
            .map(|name| format!("\"{name}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let values = (0..descriptor.rows)
            .map(|row| {
                format!(
                    "({})",
                    (0..width)
                        .map(|column| format!("?{}", row * width + column + 1))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "INSERT INTO \"{}\".\"{}\" ({columns}) VALUES {values}",
            descriptor.schema, descriptor.table
        );
        if sql.len() > 8192 {
            return Err("bulk SQL bound".into());
        }
        self.run(|connection| {
            let count = connection.insert_count(
                &sql,
                &statement
                    .bindings()
                    .iter()
                    .map(|value| value.as_deref())
                    .collect::<Vec<_>>(),
            )?;
            if count > descriptor.rows as u64 {
                return Err("bulk affected count".into());
            }
            Ok(count)
        })
    }
}
