use crate::{Connection, Error};
use pack_db::WriteKind;
use pack_db::{
    Database, Dialect, RawRows, SavepointError, SavepointSession, Session, WriteSession,
    WriteStatement,
};
#[cfg(feature = "savepoints")]
use std::{cell::Cell, rc::Rc};
#[cfg(feature = "savepoints")]
mod savepoint_boundary;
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
            { self.poisoned = true; }
            #[cfg(feature = "savepoints")]
            self.poisoned.set(true);
        }
        result
    }
}
// Only predicate grouping after WHERE/AND/OR or another opening group.
// Identifiers cannot introduce a call; all values remain bound parameters.
// Only a nonempty list of bound placeholders, capped by the driver parameter limit.
fn bound_in_list(rest: &str) -> bool {
    let mut count = 0usize;
    let mut need = true;
    for b in rest.bytes() {
        match b {
            b' ' | b'\t' | b'\r' | b'\n' => {}
            b'?' if need => {
                count += 1;
                if count > 16 {
                    return false;
                }
                need = false;
            }
            b',' if !need => need = true,
            b')' => return !need && count > 0,
            _ => return false,
        }
    }
    false
}
fn predicate_groups(sql: &str) -> bool {
    // Conservative vocabulary rejection, not a general SQL security parser.
    if sql.contains('@') || sql.contains(":=") {
        return false;
    }
    if sql
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .any(|word| {
            matches!(
                word.to_ascii_uppercase().as_str(),
                "TABLE"
                    | "VALUES"
                    | "UNION"
                    | "FOR"
                    | "CURRENT_DATE"
                    | "CURRENT_TIME"
                    | "CURRENT_TIMESTAMP"
                    | "CURRENT_USER"
                    | "CURRENT_ROLE"
                    | "CURRENT_SCHEMA"
                    | "LOCALTIME"
                    | "LOCALTIMESTAMP"
                    | "UTC_DATE"
                    | "UTC_TIME"
                    | "UTC_TIMESTAMP"
                    | "SYSDATE"
            )
        })
    {
        return false;
    }

    // One SELECT only: grouping must not admit scalar/subquery SELECTs.
    if sql
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .filter(|word| word.eq_ignore_ascii_case("SELECT"))
        .count()
        != 1
    {
        return false;
    }
    let bytes = sql.as_bytes();
    let mut depth = 0usize;
    for (i, byte) in bytes.iter().enumerate() {
        if *byte == b'(' {
            let prefix = sql[..i].trim_end();
            let word = prefix
                .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .next()
                .unwrap_or("");
            if !(prefix.ends_with('(')
                || matches!(word.to_ascii_uppercase().as_str(), "WHERE" | "AND" | "OR")
                || (word.eq_ignore_ascii_case("IN") && bound_in_list(&sql[i + 1..])))
            {
                return false;
            }
            depth += 1;
            if depth > 16 {
                return false;
            }
        } else if *byte == b')' {
            if depth == 0 || sql[..i].trim_end().ends_with('(') {
                return false;
            }
            depth -= 1;
        }
    }
    depth == 0
}
fn after_probe_identifier(input: &str) -> Option<&str> {
    let value = input.strip_prefix('`')?;
    let end = value.find('`')?;
    let name = value[..end].as_bytes();
    if name.is_empty()
        || !(name[0].is_ascii_alphabetic() || name[0] == b'_')
        || !name.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_')
    {
        return None;
    }
    Some(&value[end + 1..])
}
fn current_probe(sql: &str) -> Option<&str> {
    let body = sql
        .strip_prefix("SELECT 1 FROM ")?
        .strip_suffix(" LIMIT 1 FOR UPDATE")?;
    let next = after_probe_identifier(body)?.strip_prefix('.')?;
    let scope = after_probe_identifier(next)?;
    if !scope.is_empty() {
        let mut rest = scope.strip_prefix(" WHERE ")?;
        while !rest.is_empty() {
            rest = rest.trim_start();
            if rest.is_empty() {
                break;
            }
            if rest.starts_with('`') {
                rest = after_probe_identifier(rest)?;
                continue;
            }
            let byte = rest.as_bytes()[0];
            if matches!(byte, b'?' | b'=' | b'>' | b'<' | b'(' | b')') {
                rest = &rest[1..];
                continue;
            }
            let end = rest.bytes().take_while(|b| b.is_ascii_alphabetic()).count();
            if end == 0 || !matches!(&rest[..end], "AND" | "OR" | "FALSE") {
                return None;
            }
            rest = &rest[end..];
        }
    }
    sql.strip_suffix(" FOR UPDATE")
}
fn ordinary_select(sql: &str) -> bool {
    // Validate only the exact generated one-table current-existence probe without
    // its fixed locking suffix. Execute the original parameterized SQL unchanged.
    let sql = current_probe(sql).unwrap_or(sql);
    !(!sql.starts_with("SELECT ") || sql.contains('"') || sql.contains('$') || sql.contains(';') || sql.contains('#') || sql.contains("--") || sql.contains("/*") || !predicate_groups(sql) || sql.contains('\'') || sql.contains('\0') || sql.split_whitespace().any(|word| matches!(word.to_ascii_uppercase().as_str(), "INTO"|"OUTFILE"|"DUMPFILE"|"PROCEDURE"|"LOCK")))
}
fn ranked_identifier(value: &str) -> bool {
    let Some(value)=value.strip_prefix('`').and_then(|v|v.strip_suffix('`')) else{return false;};
    let b=value.as_bytes();!b.is_empty()&&(b[0].is_ascii_alphabetic()||b[0]==b'_')&&b.iter().all(|c|c.is_ascii_alphanumeric()||*c==b'_')
}
fn ranked_select(sql: &str) -> bool {
    if sql.len()>8192{return false;}
    let Some(body)=sql.strip_prefix("SELECT ") else{return false;};
    let Some((columns,body))=body.split_once(" FROM (SELECT ") else{return false;};
    let names:Vec<_>=columns.split(", ").collect();
    if names.is_empty()||names.len()>64||names.iter().any(|c|!ranked_identifier(c)){return false;}
    for (i,n) in names.iter().enumerate(){if names[..i].contains(n){return false;}}
    let Some(body)=body.strip_prefix(columns).and_then(|v|v.strip_prefix(", ROW_NUMBER() OVER (PARTITION BY ")) else{return false;};
    let Some((key,body))=body.split_once(" ORDER BY ") else{return false;};
    if !names.contains(&key){return false;}
    let Some((orders,body))=body.split_once(") AS `pack.rank` FROM ") else{return false;};
    let order:Vec<_>=orders.split(", ").collect();if order.is_empty()||order.len()>8{return false;}
    for value in order{let Some((name,direction))=value.rsplit_once(' ') else{return false;};if !names.contains(&name)||!matches!(direction,"ASC"|"DESC"){return false;}}
    let Some((table,body))=body.split_once(" WHERE ") else{return false;};
    let Some((schema,table))=table.split_once('.') else{return false;};
    if !ranked_identifier(schema)||!ranked_identifier(table){return false;}
    let Some((predicate,tail))=body.split_once(") AS ranked WHERE `pack.rank` <= CAST(? AS UNSIGNED) ORDER BY ") else{return false;};
    let marker=format!("{key} IN (");
    let Some((scope,parent_list))=predicate.rsplit_once(&marker) else{return false;};
    if !scope.is_empty()&&!scope.ends_with(" AND "){return false;}
    let Some(parent_list)=parent_list.strip_suffix(')') else{return false;};
    let parents:Vec<_>=parent_list.split(", ").collect();
    if parents.is_empty()||parents.len()>15||parents.iter().any(|p|*p!="?"){return false;}
    if tail!=format!("{key}, `pack.rank`")||sql.bytes().filter(|b|*b==b'?').count()>16{return false;}
    // Every predicate identifier must be a projected column; everything else
    // is an explicit portable predicate token. No literals or SQL keywords.
    let mut rest=predicate;
    while !rest.is_empty(){
      rest=rest.trim_start();if rest.is_empty(){break;}
      if let Some(v)=rest.strip_prefix('`'){
        let Some(end)=v.find('`') else{return false;};let name=&rest[..end+2];if !names.contains(&name){return false;}rest=&rest[end+2..];
      }else if rest.as_bytes()[0].is_ascii_alphabetic(){
        let end=rest.find(|c:char|!c.is_ascii_alphabetic()).unwrap_or(rest.len());let word=&rest[..end];if !matches!(word,"AND"|"OR"|"IN"|"IS"|"NOT"|"NULL"|"FALSE"){return false;}rest=&rest[end..];
      }else{let c=rest.as_bytes()[0];if !matches!(c,b'?'|b'='|b'<'|b'>'|b'('|b')'|b','){return false;}rest=&rest[1..];}
    }
    ordinary_select(&format!("SELECT {columns} FROM {schema}.{table} WHERE {predicate}"))
}
fn allowed_select(sql:&str)->bool{ordinary_select(sql)||ranked_select(sql)}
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
        if !allowed_select(sql) {
            #[cfg(not(feature = "savepoints"))]
            { self.poisoned = true; }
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
            { self.poisoned = true; }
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
            { self.poisoned = true; }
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
            { self.poisoned = true; }
            #[cfg(feature = "savepoints")]
            self.poisoned.set(true);
            return Err(Error::Unsupported);
        }
        self.check()?;
        let generated_id = statement.descriptor().is_some_and(|d| {
            d.kind == WriteKind::Insert
                && d.generated_id
                && !d.assignments.iter().any(|(name, _)| *name == "id")
        });
        let Some(plan) = statement.descriptor().and_then(crate::plan::render) else {
            #[cfg(not(feature = "savepoints"))]
            { self.poisoned = true; }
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
            let actual_key = if generated_id {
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
impl Connection {
    fn savepoint_control(&mut self, action: u32, mark: u64) -> Result<(), Error> {
        if savepoint_boundary::mn_savepoint(self.id, action, mark) == 0 {
            Ok(())
        } else {
            Err(Error::Unusable)
        }
    }
}
#[cfg(feature = "savepoints")]
struct SavepointScope<'a> {
    session: &'a mut MysqlSession,
    poison: Rc<Cell<bool>>,
    scopes: Rc<Cell<usize>>,
    finished: bool,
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

#[cfg(feature = "bulk")]
mod bulk_boundary;
#[cfg(feature = "bulk")]
impl pack_db::BulkSession for MysqlSession {
 fn execute_bulk(&mut self,statement:&pack_db::BulkStatement)->Result<u64,Error>{
  self.run(|c|{
   if !statement.supports_dialect(Dialect::Mysql){return Err(Error::Unsupported);}
   let d=statement.insert_descriptor().ok_or(Error::Unsupported)?;
   let size=d.rows.checked_mul(d.columns.len()).ok_or(Error::Bindings)?;
   if d.schema!="public"||d.rows==0||d.rows>16||d.columns.is_empty()||size>16||size!=statement.bindings().len()||size!=statement.transport_inputs().len(){return Err(Error::Bindings);}
   for (value,legacy) in statement.transport_inputs().iter().zip(statement.bindings()){
    if !matches!(value,pack_db::TransportValue::Text(text) if text==legacy){return Err(Error::Unsupported);}
    if legacy.as_ref().is_some_and(|v|v.len()>8192||std::str::from_utf8(v).is_err()){return Err(Error::Bindings);}
   }
   let mut sql=format!("INSERT INTO `{}`.`{}` (",d.schema,d.table);
   for (i,column) in d.columns.iter().enumerate(){if i!=0{sql.push_str(", ");}sql.push_str(&format!("`{column}`"));}sql.push_str(") VALUES ");
   for row in 0..d.rows{if row!=0{sql.push_str(", ");}sql.push('(');for col in 0..d.columns.len(){if col!=0{sql.push_str(", ");}sql.push_str(if statement.bindings()[row*d.columns.len()+col].is_some(){"?"}else{"NULL"});}sql.push(')');}
   if sql.len()>8192{return Err(Error::Statement);}
   if bulk_boundary::mn_tx_active(c.id)!=1{return Err(Error::Unusable);}
   let lock_sql=format!("SELECT `id` FROM `{}`.`{}` WHERE 1 = 0",d.schema,d.table);
   if !c.rows(&lock_sql,&[],1)?.is_empty()||bulk_boundary::mn_tx_active(c.id)!=1{return Err(Error::Unusable);}
   let engine=c.rows("SELECT ENGINE FROM information_schema.TABLES WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ?",&[Some(d.schema.as_bytes()),Some(d.table.as_bytes())],2)?;
   if engine.len()!=1||engine[0].len()!=1||engine[0][0].as_deref()!=Some(&b"InnoDB"[..]){return Err(Error::Unsupported);}
   let triggers=c.rows("SELECT COUNT(*) FROM information_schema.TRIGGERS WHERE TRIGGER_SCHEMA = ? AND EVENT_OBJECT_TABLE = ?",&[Some(d.schema.as_bytes()),Some(d.table.as_bytes())],2)?;
   if triggers.len()!=1||triggers[0].len()!=1||triggers[0][0].as_deref()!=Some(&b"0"[..]){return Err(Error::Unsupported);}
   if bulk_boundary::mn_tx_active(c.id)!=1{return Err(Error::Unusable);}
   if crate::boundary::mn_prepare(c.id,sql.as_bytes())!=0{return Err(Error::Statement);}
   let mut index=0u32;for value in statement.bindings(){if let Some(bytes)=value{if crate::boundary::mn_bind(c.id,index,bytes)!=0{return Err(Error::Bindings);}index+=1;}}
   let mut affected=0;if bulk_boundary::mn_execute_count(c.id,&mut affected)!=0{return Err(Error::Execute);}
   if bulk_boundary::mn_tx_active(c.id)!=1{return Err(Error::Unusable);}
   if affected>d.rows as u64{return Err(Error::Result);}Ok(affected)
  })
 }
}
