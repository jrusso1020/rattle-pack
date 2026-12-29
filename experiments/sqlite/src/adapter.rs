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
fn validate_typed(legacy: &[Option<&[u8]>], typed: &[TransportValue]) -> Result<(), String> {
    if legacy.len() != typed.len() {
        return Err("typed binding count".into());
    }
    for (old, value) in legacy.iter().zip(typed) {
        let encoded = value
            .clone()
            .into_text(TextEncoding::PostgresBinaryHex)
            .map_err(|_| "invalid typed binding")?;
        if encoded.as_deref() != *old {
            return Err("typed binding mismatch".into());
        }
    }
    Ok(())
}
impl Database for Sqlite {
    type Error = String;
    type Tx = SqliteSession;
    fn all<Q: ReadQuery>(&self, query: Q) -> Result<Vec<Q::Output>, FetchError<Self::Error>> {
        query.run_typed(self.dialect(), true, |sql, params, typed, formats, max| {
            self.select_typed(sql, params, typed, formats, max)
        })
    }
    fn supports_binary_transport(&self) -> bool {
        true
    }
    fn select_typed(
        &self,
        sql: &str,
        legacy: &[&[u8]],
        typed: &[TransportValue],
        formats: &[TransportKind],
        max: usize,
    ) -> Result<RawRows, String> {
        if formats.is_empty() {
            if typed.iter().any(|v| v.kind() == TransportKind::Binary) {
                return Err("Binary result format required".into());
            }
            if !typed.is_empty() {
                validate_typed(&legacy.iter().map(|v| Some(*v)).collect::<Vec<_>>(), typed)?;
            }
            return self.select(sql, legacy, max);
        }
        validate_typed(&legacy.iter().map(|v| Some(*v)).collect::<Vec<_>>(), typed)?;
        self.connect()?.typed_query(sql, typed, formats, max)
    }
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
    fn all<Q: ReadQuery>(&mut self, query: Q) -> Result<Vec<Q::Output>, FetchError<Self::Error>> {
        query.run_typed(self.dialect(), true, |sql, params, typed, formats, max| {
            self.select_typed(sql, params, typed, formats, max)
        })
    }
    fn supports_binary_transport(&self) -> bool {
        true
    }
    fn select_typed(
        &mut self,
        sql: &str,
        legacy: &[&[u8]],
        typed: &[TransportValue],
        formats: &[TransportKind],
        max: usize,
    ) -> Result<RawRows, String> {
        if formats.is_empty() {
            if typed.iter().any(|v| v.kind() == TransportKind::Binary) {
                return Err("Binary result format required".into());
            }
            if !typed.is_empty() {
                validate_typed(&legacy.iter().map(|v| Some(*v)).collect::<Vec<_>>(), typed)?;
            }
            return self.select(sql, legacy, max);
        }
        validate_typed(&legacy.iter().map(|v| Some(*v)).collect::<Vec<_>>(), typed)?;
        self.run(|connection| connection.guarded_typed_query(sql, typed, formats, max))
    }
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
        if !s.supports_transport(pack_db::Dialect::Sqlite, true) {
            return Err(String::from("unsupported Binary transport"));
        }
        validate_typed(
            &s.bindings()
                .iter()
                .map(|v| v.as_deref())
                .collect::<Vec<_>>(),
            s.transport_inputs(),
        )?;
        self.run(|connection| {
            connection.typed_query(s.sql(), s.transport_inputs(), s.result_formats(), 1)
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
