use crate::Connection;
use pack_db::*;
/// File-backed database; the application file is exposed as the shared `public` namespace.
/// Every operation owns one connection, so failed cleanup cannot return it to a pool.
pub struct Sqlite {
    path: String,
}
pub struct SqliteSession {
    connection: Connection,
    finished: bool,
    marks: usize,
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
        })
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
        self.connection
            .guarded_query(s, &p.iter().map(|v| Some(*v)).collect::<Vec<_>>(), m)
    }
    fn commit(mut self) -> Result<(), String> {
        self.connection.execute("COMMIT")?;
        self.finished = true;
        Ok(())
    }
    fn rollback(mut self) -> Result<(), String> {
        self.connection.execute("ROLLBACK")?;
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
        self.connection.query(
            s.sql(),
            &s.bindings()
                .iter()
                .map(|v| v.as_deref())
                .collect::<Vec<_>>(),
            1,
        )
    }
}
impl SavepointSession for SqliteSession {
    fn savepoint<T, E, F>(&mut self, op: F) -> Result<T, SavepointError<E, String>>
    where
        F: FnOnce(&mut Self) -> Result<T, E>,
    {
        self.marks = self
            .marks
            .checked_add(1)
            .ok_or_else(|| SavepointError::Begin(String::from("savepoint counter overflow")))?;
        let name = format!("pack_mark_{}", self.marks);
        self.connection
            .execute(&format!("SAVEPOINT {name}"))
            .map_err(SavepointError::Begin)?;
        match op(self) {
            Ok(value) => {
                self.connection
                    .execute(&format!("RELEASE {name}"))
                    .map_err(|release| SavepointError::Release {
                        operation: None,
                        release: Box::new(release),
                    })?;
                Ok(value)
            }
            Err(operation) => {
                if let Err(rollback) = self.connection.execute(&format!("ROLLBACK TO {name}")) {
                    return Err(SavepointError::Rollback {
                        operation,
                        rollback: Box::new(rollback),
                    });
                }
                if let Err(release) = self.connection.execute(&format!("RELEASE {name}")) {
                    return Err(SavepointError::Release {
                        operation: Some(operation),
                        release: Box::new(release),
                    });
                }
                Err(SavepointError::Operation(operation))
            }
        }
    }
}
use pack_model::migration::{Applied, MigrationSession};
impl MigrationSession for SqliteSession {
    fn lock_migrations(&mut self) -> Result<(), String> {
        Ok(())
    } // BEGIN IMMEDIATE already owns the writer reservation.
    fn history_after(&mut self, v: usize) -> Result<Vec<Applied>, String> {
        if self
            .connection
            .query(
                "SELECT name FROM public.sqlite_master WHERE name='pack_migrations'",
                &[],
                1,
            )?
            .is_empty()
        {
            return Ok(vec![]);
        }
        let v = v.to_string();
        self.connection.query("SELECT version,name,sql FROM public.pack_migrations WHERE version>?1 ORDER BY version LIMIT 128",&[Some(v.as_bytes())],128)?.into_iter().map(|r|{if r.len()!=3{return Err(String::from("ledger row shape"));}Ok(Applied{version:std::str::from_utf8(r[0].as_deref().ok_or("null version")?).map_err(|_|"version encoding")?.parse().map_err(|_|"version value")?,name:r[1].clone().ok_or("null name")?,sql:r[2].clone().ok_or("null sql")?})}).collect()
    }
    fn prepare_migrations(&mut self) -> Result<(), String> {
        self.connection.execute("CREATE TABLE IF NOT EXISTS public.pack_migrations(version INTEGER PRIMARY KEY,name TEXT NOT NULL,sql TEXT NOT NULL)")
    }
    fn install(&mut self, m: &Migration) -> Result<(), String> {
        self.connection.script(m.sql())?;
        let v = m.version.to_string();
        self.connection.query(
            "INSERT INTO public.pack_migrations VALUES(?1,?2,?3)",
            &[
                Some(v.as_bytes()),
                Some(m.name.as_bytes()),
                Some(m.sql().as_bytes()),
            ],
            0,
        )?;
        Ok(())
    }
}
