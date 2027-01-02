use crate::{Connection, Error};
use pack_db::WriteKind;
use pack_db::{Database, Dialect, RawRows, Session, WriteSession, WriteStatement};
#[cfg(feature = "savepoints")]
use pack_db::{SavepointError, SavepointSession};
#[cfg(feature = "savepoints")]
use std::{cell::Cell, rc::Rc};
pub struct Mysql {
    port: u16,
}
pub struct MysqlSession {
    connection: Connection,
    finished: bool,
    #[cfg(not(feature = "savepoints"))]
    poisoned: bool,
    #[cfg(feature = "savepoints")]
    poisoned: Rc<Cell<bool>>,
    #[cfg(feature = "savepoints")]
    scopes: Rc<Cell<usize>>,
    #[cfg(feature = "savepoints")]
    marks: u64,
    #[cfg(feature = "savepoints")]
    tainted: Rc<Cell<bool>>,
}
impl Mysql {
    pub fn open(port: u16) -> Result<Self, Error> {
        Connection::open(port)?;
        Ok(Self { port })
    }
}
impl Database for Mysql {
    type Error = Error;
    type Tx = MysqlSession;
    fn dialect(&self) -> Dialect {
        Dialect::Mysql
    }
    fn select(&self, sql: &str, params: &[&[u8]], max: usize) -> Result<RawRows, Error> {
        let mut tx = self.begin()?;
        let result = tx.select(sql, params, max)?;
        tx.rollback()?;
        Ok(result)
    }
    fn begin(&self) -> Result<MysqlSession, Error> {
        let mut connection = Connection::open(self.port)?;
        connection.control(0)?;
        Ok(MysqlSession {
            connection,
            finished: false,
            #[cfg(not(feature = "savepoints"))]
            poisoned: false,
            #[cfg(feature = "savepoints")]
            poisoned: Rc::new(Cell::new(false)),
            #[cfg(feature = "savepoints")]
            scopes: Rc::new(Cell::new(0)),
            #[cfg(feature = "savepoints")]
            marks: 0,
            #[cfg(feature = "savepoints")]
            tainted: Rc::new(Cell::new(false)),
        })
    }
}
impl MysqlSession {
    #[cfg(not(feature = "savepoints"))]
    fn check(&self) -> Result<(), Error> {
        if self.poisoned {
            Err(Error::Unusable)
        } else {
            Ok(())
        }
    }
    #[cfg(feature = "savepoints")]
    fn check(&self) -> Result<(), Error> {
        if self.poisoned.get() {
            Err(Error::Unusable)
        } else {
            Ok(())
        }
    }
    fn run<T>(&mut self, op: impl FnOnce(&mut Connection) -> Result<T, Error>) -> Result<T, Error> {
        self.check()?;
        let result = op(&mut self.connection);
        if result.is_err() {
            #[cfg(not(feature = "savepoints"))]
            {
                self.poisoned = true;
            }
            #[cfg(feature = "savepoints")]
            self.poisoned.set(true);
        }
        result
    }
}
impl Session for MysqlSession {
    type Error = Error;
    fn dialect(&self) -> Dialect {
        Dialect::Mysql
    }
    fn query(&mut self, sql: &'static str, params: &[&[u8]], max: usize) -> Result<RawRows, Error> {
        self.select(sql, params, max)
    }
    fn select(&mut self, sql: &str, params: &[&[u8]], max: usize) -> Result<RawRows, Error> {
        // Reject other dialects/unsupported generated paths; never translate SQL text.
        if !sql.starts_with("SELECT ") || sql.contains('"') || sql.contains('$') {
            #[cfg(not(feature = "savepoints"))]
            {
                self.poisoned = true;
            }
            #[cfg(feature = "savepoints")]
            self.poisoned.set(true);
            return Err(Error::Unsupported);
        }
        self.run(|c| {
            c.rows(
                sql,
                &params.iter().map(|v| Some(*v)).collect::<Vec<_>>(),
                max,
            )
        })
    }
    fn commit(mut self) -> Result<(), Error> {
        #[cfg(feature = "savepoints")]
        if self.scopes.get() != 0 {
            #[cfg(not(feature = "savepoints"))]
            {
                self.poisoned = true;
            }
            #[cfg(feature = "savepoints")]
            self.poisoned.set(true);
            return Err(Error::Unusable);
        }
        self.check()?;
        self.connection.control(1)?;
        self.finished = true;
        Ok(())
    }
    fn rollback(mut self) -> Result<(), Error> {
        #[cfg(feature = "savepoints")]
        if self.scopes.get() != 0 {
            #[cfg(not(feature = "savepoints"))]
            {
                self.poisoned = true;
            }
            #[cfg(feature = "savepoints")]
            self.poisoned.set(true);
            return Err(Error::Unusable);
        }
        self.connection.control(2)?;
        self.finished = true;
        Ok(())
    }
}
impl Drop for MysqlSession {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.connection.control(2);
        }
    }
}
impl WriteSession for MysqlSession {
    fn execute_write(&mut self, statement: &WriteStatement) -> Result<RawRows, Error> {
        if !statement.supports_dialect(pack_db::Dialect::Mysql) {
            #[cfg(not(feature = "savepoints"))]
            {
                self.poisoned = true;
            }
            #[cfg(feature = "savepoints")]
            self.poisoned.set(true);
            return Err(Error::Unsupported);
        }
        self.check()?;
        let Some(descriptor) = statement.descriptor() else {
            #[cfg(not(feature = "savepoints"))]
            {
                self.poisoned = true;
            }
            #[cfg(feature = "savepoints")]
            self.poisoned.set(true);
            return Err(Error::Unsupported);
        };
        let generated = descriptor.kind == WriteKind::Insert
            && descriptor.generated_id
            && !descriptor.assignments.iter().any(|(name, _)| *name == "id");
        let Some(plan) = crate::plan::render(descriptor) else {
            #[cfg(not(feature = "savepoints"))]
            {
                self.poisoned = true;
            }
            #[cfg(feature = "savepoints")]
            self.poisoned.set(true);
            return Err(Error::Unsupported);
        };
        self.run(|c| {
            let before = if plan.kind != WriteKind::Insert {
                c.rows(
                    &plan.matched_read,
                    &plan
                        .predicates
                        .iter()
                        .map(|v| v.as_deref())
                        .collect::<Vec<_>>(),
                    2,
                )?
            } else {
                Vec::new()
            };
            if before.len() > 1 {
                return Err(Error::Result);
            }
            if plan.kind != WriteKind::Insert && before.is_empty() {
                return Ok(Vec::new());
            }
            let bindings = plan.mutation_bindings(&before)?;
            let parameters = bindings.iter().map(|v| v.as_deref()).collect::<Vec<_>>();
            let actual_key = if generated {
                c.execute_generated(&plan.sql, &parameters)?
            } else {
                c.execute(&plan.sql, &parameters)?;
                plan.key.clone()
            };
            let key = [Some(actual_key.as_slice())];
            if plan.kind == WriteKind::Delete {
                return Ok(before);
            }
            let rows = c.rows(&plan.read, &key, 2)?;
            if rows.len() != 1 {
                return Err(Error::Result);
            }
            Ok(rows)
        })
    }
}

#[cfg(feature = "savepoints")]
struct SavepointScope<'a> {
    session: &'a mut MysqlSession,
    poison: Rc<Cell<bool>>,
    scopes: Rc<Cell<usize>>,
    finished: bool,
    #[cfg(feature = "savepoints")]
    tainted: Rc<Cell<bool>>,
}
#[cfg(feature = "savepoints")]
impl Drop for SavepointScope<'_> {
    fn drop(&mut self) {
        self.scopes.set(self.scopes.get().saturating_sub(1));
        if !self.finished {
            self.tainted.set(true);
            self.poison.set(true);
            self.session.poisoned.set(true);
        }
    }
}
#[cfg(feature = "savepoints")]
impl SavepointSession for MysqlSession {
    fn savepoint<T, E, F>(&mut self, op: F) -> Result<T, SavepointError<E, Error>>
    where
        F: FnOnce(&mut Self) -> Result<T, E>,
    {
        self.check().map_err(SavepointError::Begin)?;
        let depth = self
            .scopes
            .get()
            .checked_add(1)
            .ok_or(SavepointError::Begin(Error::Unusable))?;
        let mark = self
            .marks
            .checked_add(1)
            .ok_or(SavepointError::Begin(Error::Unusable))?;
        self.marks = mark;
        self.scopes.set(depth);
        let poison = Rc::clone(&self.poisoned);
        let scopes = Rc::clone(&self.scopes);
        let tainted = Rc::clone(&self.tainted);
        let mut scope = SavepointScope {
            session: self,
            poison,
            scopes,
            finished: false,
            tainted,
        };
        scope
            .session
            .connection
            .savepoint_control(0, mark)
            .map_err(SavepointError::Begin)?;
        let operation = op(scope.session);
        if !Rc::ptr_eq(&scope.poison, &scope.session.poisoned) || scope.tainted.get() {
            return Err(SavepointError::Release {
                operation: operation.err(),
                release: Box::new(Error::Unusable),
            });
        }
        match operation {
            Ok(value) => {
                if scope.session.poisoned.get() {
                    return Err(SavepointError::Release {
                        operation: None,
                        release: Box::new(Error::Unusable),
                    });
                }
                scope
                    .session
                    .connection
                    .savepoint_control(2, mark)
                    .map_err(|release| SavepointError::Release {
                        operation: None,
                        release: Box::new(release),
                    })?;
                scope.finished = true;
                Ok(value)
            }
            Err(operation) => {
                if let Err(rollback) = scope.session.connection.savepoint_control(1, mark) {
                    return Err(SavepointError::Rollback {
                        operation,
                        rollback: Box::new(rollback),
                    });
                }
                // The successful rollback acknowledges the original mark on this connection.
                if let Err(release) = scope.session.connection.savepoint_control(2, mark) {
                    return Err(SavepointError::Release {
                        operation: Some(operation),
                        release: Box::new(release),
                    });
                }
                scope.session.poisoned.set(false);
                scope.finished = true;
                Err(SavepointError::Operation(operation))
            }
        }
    }
}

impl pack_db::BulkSession for MysqlSession {
    fn execute_bulk(&mut self, statement: &pack_db::BulkStatement) -> Result<u64, Error> {
        if !statement.supports_dialect(Dialect::Mysql) {
            return Err(Error::Bindings);
        }
        let d = statement.insert_descriptor().ok_or(Error::Bindings)?;
        let columns = d
            .columns
            .iter()
            .map(|name| format!("`{name}`"))
            .collect::<Vec<_>>()
            .join(", ");
        let values = (0..d.rows)
            .map(|row| {
                format!(
                    "({})",
                    (0..d.columns.len())
                        .map(|column| {
                            if statement.bindings()[row * d.columns.len() + column].is_none() {
                                "NULL"
                            } else {
                                "?"
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "INSERT INTO `{}`.`{}` ({columns}) VALUES {}",
            d.schema, d.table, values
        );
        if sql.len() > 8192 {
            return Err(Error::Bindings);
        }
        self.run(|connection|{
            if !connection.tx_active()? {return Err(Error::Unusable);}
            let lock_sql=format!("SELECT `id` FROM `{}`.`{}` WHERE 1 = 0",d.schema,d.table);
            if !connection.rows(&lock_sql,&[],0)?.is_empty() || !connection.tx_active()? {return Err(Error::Unusable);}
            if connection.scalar("SELECT ENGINE FROM information_schema.TABLES WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ?",&[Some(d.schema.as_bytes()),Some(d.table.as_bytes())])?.as_deref()!=Some(b"InnoDB") {return Err(Error::Unsupported);}
            if connection.scalar("SELECT COUNT(*) FROM information_schema.TRIGGERS WHERE TRIGGER_SCHEMA = ? AND EVENT_OBJECT_TABLE = ?",&[Some(d.schema.as_bytes()),Some(d.table.as_bytes())])?.as_deref()!=Some(b"0") {return Err(Error::Unsupported);}
            if !connection.tx_active()? {return Err(Error::Unusable);}
            let count=connection.execute_count(&sql,&statement.bindings().iter().filter_map(|v|v.as_deref().map(Some)).collect::<Vec<_>>())?;
            if !connection.tx_active()? {return Err(Error::Unusable);}
            if count>d.rows as u64{return Err(Error::Result);}
            Ok(count)
        })
    }
}
