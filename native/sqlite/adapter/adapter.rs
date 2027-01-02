use super::boundary::Connection;
use crate::pack_db::*;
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
        let mut c = Connection::open(b":memory:").ok_or("native open")?;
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
        let mut c = self.connect()?;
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
        operation: impl FnOnce(&mut Connection) -> Result<T, String>,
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
        if !s.supports_dialect(crate::pack_db::Dialect::Sqlite) { return Err(String::from("unsupported Binary transport")); }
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
use crate::pack_model::migration::{Applied, MigrationSession};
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

#[cfg(feature = "bulk")]
mod bulk_boundary;
#[cfg(feature = "bulk")]
impl BulkSession for SqliteSession {
 fn execute_bulk(&mut self,statement:&BulkStatement)->Result<u64,String>{
  self.connection.transaction_check(&self.poisoned)?;
  self.poisoned.set(true);
  let result=(||{
   if !statement.supports_dialect(Dialect::Sqlite){return Err("unsupported bulk dialect".into());}
   let d=statement.insert_descriptor().ok_or("plain bulk INSERT required")?;
   let size=d.rows.checked_mul(d.columns.len()).ok_or("bulk width overflow")?;
   if d.schema!="public"||d.rows==0||d.rows>16||d.columns.is_empty()||size>16||size!=statement.bindings().len()||size!=statement.transport_inputs().len(){return Err("invalid bulk shape".into());}
   for (value,legacy) in statement.transport_inputs().iter().zip(statement.bindings()){
    match value {TransportValue::Text(text) if text==legacy=>{},_=>return Err("unsupported bulk transport".into())}
    if legacy.as_ref().is_some_and(|v|v.len()>8192){return Err("bulk binding limit".into());}
   }
   let mut sql=format!("INSERT INTO \"{}\".\"{}\" (",d.schema,d.table);
   for (i,column) in d.columns.iter().enumerate(){if i!=0{sql.push_str(", ");}sql.push_str(&format!("\"{column}\""));}
   sql.push_str(") VALUES ");
   for row in 0..d.rows{if row!=0{sql.push_str(", ");}sql.push('(');for col in 0..d.columns.len(){if col!=0{sql.push_str(", ");}sql.push_str(&format!("?{}",row*d.columns.len()+col+1));}sql.push(')');}
   if sql.len()>8192{return Err("bulk SQL limit".into());}
   let stmt=self.connection.prepare_mode(sql.as_bytes(),true).ok_or("bulk prepare")?;
   let mut columns=0;let mut parameters=0;
   if super::boundary::ps_shape(stmt.id,&mut columns,&mut parameters)!=0||columns!=0||parameters!=size{return Err("bulk prepared shape".into());}
   for (i,value) in statement.bindings().iter().enumerate(){let (bytes,null)=match value{Some(v)=>(v.as_slice(),0),None=>(&[][..],1)};if super::boundary::ps_bind(stmt.id,(i+1) as i32,bytes,null)!=0{return Err("bulk bind".into());}}
   if super::boundary::ps_step(stmt.id)!=3{return Err("bulk step".into());}
   let mut affected=0;if bulk_boundary::ps_changes(stmt.id,&mut affected)!=0||affected>d.rows as u64{return Err("bulk affected count".into());}
   Ok(affected)
  })();
  if result.is_ok(){if !self.connection.in_transaction(){return Err("outer transaction ended during bulk insert".into());}self.poisoned.set(false);}
  result
 }
}
