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
        Connection::open(port.into()).ok_or(Error::Connect)?;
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
        let mut connection = Connection::open(self.port.into()).ok_or(Error::Connect)?;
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
// Only predicate grouping after WHERE/AND/OR or another opening group.
// Identifiers cannot introduce a call; all values remain bound parameters.
fn predicate_groups(sql: &str) -> bool {
    // Conservative vocabulary rejection, not a general SQL security parser.
    if sql.contains('@') || sql.contains(":=") { return false; }
    if sql.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').any(|word| matches!(word.to_ascii_uppercase().as_str(),
        "TABLE"|"VALUES"|"UNION"|"FOR"|"CURRENT_DATE"|"CURRENT_TIME"|"CURRENT_TIMESTAMP"|"CURRENT_USER"|"CURRENT_ROLE"|"CURRENT_SCHEMA"|"LOCALTIME"|"LOCALTIMESTAMP"|"UTC_DATE"|"UTC_TIME"|"UTC_TIMESTAMP"|"SYSDATE")) { return false; }

    // One SELECT only: grouping must not admit scalar/subquery SELECTs.
    if sql.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').filter(|word| word.eq_ignore_ascii_case("SELECT")).count() != 1 { return false; }
    let bytes=sql.as_bytes();let mut depth=0usize;
    for (i,byte) in bytes.iter().enumerate() {
        if *byte==b'(' {
            let prefix=sql[..i].trim_end();
            let word=prefix.rsplit(|c:char| !c.is_ascii_alphanumeric() && c!='_').next().unwrap_or("");
            if !(prefix.ends_with('(') || matches!(word.to_ascii_uppercase().as_str(),"WHERE"|"AND"|"OR")) {return false;}
            depth+=1;if depth>16{return false;}
        } else if *byte==b')' {
            if depth==0 || sql[..i].trim_end().ends_with('(') {return false;}
            depth-=1;
        }
    }
    depth==0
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
        if !sql.starts_with("SELECT ") || sql.contains('"') || sql.contains('$') || sql.contains(';') || sql.contains('#') || sql.contains("--") || sql.contains("/*") || !predicate_groups(sql) || sql.contains('\'') || sql.contains('\0') || sql.split_whitespace().any(|word| matches!(word.to_ascii_uppercase().as_str(), "INTO"|"OUTFILE"|"DUMPFILE"|"PROCEDURE"|"LOCK")) {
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
        self.check()?;
        let Some(plan) = statement.descriptor().and_then(crate::plan::render) else {
            self.poisoned = true;
            return Err(Error::Unsupported);
        };
        self.run(|c| {
            let key = [Some(plan.key.as_slice())];
            let before = if plan.kind != WriteKind::Insert {
                c.rows(&plan.matched_read, &plan.predicates.iter().map(|v|v.as_deref()).collect::<Vec<_>>(), 2)?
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
            c.execute(
                &plan.sql,
                &bindings
                    .iter()
                    .map(|v| v.as_deref())
                    .collect::<Vec<_>>(),
            )?;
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
