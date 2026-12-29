use crate::{Connection, Error};
use pack_db::WriteKind;
use pack_db::{Database, Dialect, RawRows, Session, WriteSession, WriteStatement};
pub struct Mysql {
    port: u16,
}
pub struct MysqlSession {
    connection: Connection,
    finished: bool,
    poisoned: bool,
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
            poisoned: false,
        })
    }
}
impl MysqlSession {
    fn check(&self) -> Result<(), Error> {
        if self.poisoned {
            Err(Error::Unusable)
        } else {
            Ok(())
        }
    }
    fn run<T>(&mut self, op: impl FnOnce(&mut Connection) -> Result<T, Error>) -> Result<T, Error> {
        self.check()?;
        let result = op(&mut self.connection);
        if result.is_err() {
            self.poisoned = true;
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
            self.poisoned = true;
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
        self.check()?;
        self.connection.control(1)?;
        self.finished = true;
        Ok(())
    }
    fn rollback(mut self) -> Result<(), Error> {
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
            self.poisoned = true;
            return Err(Error::Unsupported);
        }
        self.check()?;
        let Some(descriptor) = statement.descriptor() else {
            self.poisoned = true;
            return Err(Error::Unsupported);
        };
        let generated = descriptor.kind == WriteKind::Insert
            && descriptor.generated_id
            && !descriptor.assignments.iter().any(|(name, _)| *name == "id");
        let Some(plan) = crate::plan::render(&descriptor) else {
            self.poisoned = true;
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
