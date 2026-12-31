//! Explicit plain typed inserts. Legacy query and database dispatch is unchanged.
mod blob_boundary;
mod blob_driver;
mod boundary;
use blob_driver::{Format, Value};
use boundary::{ps_step, Connection};
use pack_db::*;
pub struct TypedSqlite {
    path: String,
}
fn control(c: &mut Connection, sql: &str) -> Result<(), String> {
    let s = c
        .prepare_mode(sql.as_bytes(), false)
        .ok_or("control prepare")?;
    if ps_step(s.id) == 3 {
        Ok(())
    } else {
        Err("control failed".into())
    }
}
impl TypedSqlite {
    pub fn open(path: impl Into<String>) -> Result<Self, String> {
        let path = path.into();
        if path.is_empty() || path == ":memory:" || path.starts_with("file:") || path.contains('\0')
        {
            return Err("plain persistent file path required".into());
        }
        drop(Connection::open(path.as_bytes()).ok_or("open")?);
        Ok(Self { path })
    }
    pub fn begin(&self) -> Result<TypedSqliteTransaction, String> {
        let mut connection = Connection::open(self.path.as_bytes()).ok_or("open")?;
        control(&mut connection, "BEGIN IMMEDIATE")?;
        Ok(TypedSqliteTransaction {
            database: TypedSqlite {
                path: self.path.clone(),
            },
            connection,
            poisoned: false,
            finished: false,
        })
    }
    pub fn insert<M: Model>(&self, change: Insert<M>) -> Result<M, String> {
        self.insert_inner(change, None)
    }
    fn insert_inner<M: Model>(
        &self,
        change: Insert<M>,
        provided: Option<&mut Connection>,
    ) -> Result<M, String> {
        let statement = change.statement().map_err(|_| "invalid insert")?;
        let d = statement.descriptor().ok_or("unsupported insert options")?;
        if d.kind != WriteKind::Insert
            || d.schema != "public"
            || d.increment.is_some()
            || !d.equalities.is_empty()
            || !d.transport_equalities.is_empty()
            || d.transport_assignments.is_empty()
            || d.transport_assignments.len() != d.assignments.len()
            || d.columns.len() != d.result_formats.len()
        {
            return Err("unsupported insert shape".into());
        }
        let mut names = Vec::new();
        let mut slots = Vec::new();
        let mut args = Vec::new();
        for ((name, value), (old_name, old)) in d.transport_assignments.iter().zip(&d.assignments) {
            if matches!(value,TransportValue::Binary(Some(b)) if b.len()>4095) {
                return Err("binary limit".into());
            }
            if name != old_name
                || value
                    .clone()
                    .into_text(TextEncoding::PostgresBinaryHex)
                    .map_err(|_| "invalid transport")?
                    != *old
            {
                return Err("invalid transport".into());
            }
            names.push(format!("\"{name}\""));
            match value {
                TransportValue::Text(None) | TransportValue::Binary(None) => {
                    slots.push("NULL".into())
                }
                TransportValue::Text(Some(b)) => {
                    args.push(Value::Text(Some(b)));
                    slots.push(format!("?{}", args.len()));
                }
                TransportValue::Binary(Some(b)) => {
                    if b.len() > 4095 {
                        return Err("binary limit".into());
                    }
                    args.push(Value::Blob(Some(b)));
                    slots.push(format!("?{}", args.len()));
                }
            }
        }
        let returning = d
            .columns
            .iter()
            .map(|n| format!("\"{n}\""))
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "INSERT INTO main.\"{}\" ({}) VALUES ({}) RETURNING {returning}",
            d.table,
            names.join(","),
            slots.join(",")
        );
        let fs = d
            .result_formats
            .iter()
            .map(|f| {
                if *f == TransportKind::Binary {
                    Format::Blob
                } else {
                    Format::Text
                }
            })
            .collect::<Vec<_>>();
        let standalone = provided.is_none();
        let mut owned = if standalone {
            Some(Connection::open(self.path.as_bytes()).ok_or("open")?)
        } else {
            None
        };
        let c = match provided {
            Some(c) => c,
            None => owned.as_mut().ok_or("open")?,
        };
        if standalone {
            control(c, "BEGIN IMMEDIATE")?;
        }
        let result = (|| {
            let mut rows = c.blob_query(&sql, &args, &fs, 1)?;
            if rows.len() != 1 {
                return Err("cardinality".into());
            }
            let mut row = rows.pop().ok_or("cardinality")?;
            if row.len() != fs.len() {
                return Err("result shape".into());
            }
            let mut total = 0usize;
            for (v, f) in row.iter().zip(&fs) {
                if let Some(b) = v {
                    let n = match f {
                        Format::Blob => b
                            .len()
                            .checked_mul(2)
                            .and_then(|n| n.checked_add(2))
                            .ok_or("result size")?,
                        Format::Text => b.len(),
                    };
                    total = total.checked_add(n).ok_or("result size")?;
                    if total > 1048576 {
                        return Err("result cap".into());
                    }
                }
            }
            for (v, f) in row.iter_mut().zip(fs) {
                if let (Some(b), Format::Blob) = (v, f) {
                    *b = Binary::new(b).map_err(|_| "binary result")?.to_bind_bytes();
                }
            }
            M::from_row(&row).map_err(|_| String::from("decode"))
        })();
        match result {
            Ok(model) => {
                if standalone {
                    control(c, "COMMIT")?;
                }
                Ok(model)
            }
            Err(e) => {
                if standalone {
                    let _ = control(c, "ROLLBACK");
                }
                Err(e)
            }
        }
    }
    pub fn update_with_key<M: Entity>(
        &self,
        change: Update<M>,
        key: Column<M, Id>,
    ) -> Result<Option<M>, String> {
        self.update_with_key_inner(change, key, None)
    }
    fn update_with_key_inner<M: Entity>(
        &self,
        change: Update<M>,
        key: Column<M, Id>,
        provided: Option<&mut Connection>,
    ) -> Result<Option<M>, String> {
        let table = M::table().map_err(|_| "table")?;
        let (schema, table_name, columns, key_name) =
            table.key_read_metadata(&key).map_err(|_| "key")?;
        if schema != "public" || key_name != "id" {
            return Err("unsupported update key".into());
        }
        let statement = change.statement().map_err(|_| "invalid update")?;
        let d = statement.descriptor().ok_or("unsupported update options")?;
        if d.kind != WriteKind::Update
            || d.schema != schema
            || d.table != table_name
            || d.columns != columns
            || d.increment.is_some()
            || d.equalities.len() != 1
            || d.equalities[0].0 != key_name
            || d.transport_equalities.len() != 1
            || d.transport_equalities[0].0 != key_name
            || d.transport_assignments.is_empty()
            || d.transport_assignments.len() != d.assignments.len()
            || d.columns.len() != d.result_formats.len()
        {
            return Err("unsupported update shape".into());
        }
        let id = d.equalities[0].1.clone();
        if Id::parse(&id).ok_or("Id")?.to_bind_bytes() != id
            || d.transport_equalities[0].1 != TransportValue::Text(Some(id.clone()))
        {
            return Err("invalid Id transport".into());
        }
        let mut names: Vec<String> = Vec::new();
        let mut slots = Vec::new();
        let mut args = Vec::new();
        for ((name, value), (old_name, old)) in d.transport_assignments.iter().zip(&d.assignments) {
            if matches!(value,TransportValue::Binary(Some(b)) if b.len()>4095) {
                return Err("binary limit".into());
            }
            if name != old_name
                || value
                    .clone()
                    .into_text(TextEncoding::PostgresBinaryHex)
                    .map_err(|_| "invalid transport")?
                    != *old
            {
                return Err("invalid transport".into());
            }
            if *name == key_name {
                return Err("key mutation unsupported".into());
            }
            names.push(format!("\"{name}\""));
            match value {
                TransportValue::Text(None) | TransportValue::Binary(None) => {
                    slots.push("NULL".into())
                }
                TransportValue::Text(Some(b)) => {
                    args.push(Value::Text(Some(b)));
                    slots.push(format!("?{}", args.len()));
                }
                TransportValue::Binary(Some(b)) => {
                    if b.len() > 4095 {
                        return Err("binary limit".into());
                    }
                    args.push(Value::Blob(Some(b)));
                    slots.push(format!("?{}", args.len()));
                }
            }
        }
        let returning = d
            .columns
            .iter()
            .map(|n| format!("\"{n}\""))
            .collect::<Vec<_>>()
            .join(",");
        args.push(Value::Text(Some(&id)));
        let sets = names
            .iter()
            .zip(&slots)
            .map(|(n, v)| format!("{n}={v}"))
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "UPDATE main.\"{}\" SET {sets} WHERE \"{key_name}\"=?{} RETURNING {returning}",
            d.table,
            args.len()
        );
        let fs = d
            .result_formats
            .iter()
            .map(|f| {
                if *f == TransportKind::Binary {
                    Format::Blob
                } else {
                    Format::Text
                }
            })
            .collect::<Vec<_>>();
        let standalone = provided.is_none();
        let mut owned = if standalone {
            Some(Connection::open(self.path.as_bytes()).ok_or("open")?)
        } else {
            None
        };
        let c = match provided {
            Some(c) => c,
            None => owned.as_mut().ok_or("open")?,
        };
        if standalone {
            control(c, "BEGIN IMMEDIATE")?;
        }
        let result = (|| {
            require_rowid_key(c, d.table)?;
            let triggers = c.blob_query(
                "SELECT COUNT(*) FROM main.sqlite_schema WHERE type='trigger' AND tbl_name=?1 COLLATE NOCASE",
                &[Value::Text(Some(d.table.as_bytes()))],
                &[Format::Text],
                1,
            )?;
            if triggers != vec![vec![Some(b"0".to_vec())]] {
                return Err("trigger-free table required".into());
            }
            let mut rows = c.blob_query(&sql, &args, &fs, 1)?;
            if rows.is_empty() {
                return Ok(None);
            }
            if rows.len() != 1 {
                return Err("cardinality".into());
            }
            let mut row = rows.pop().ok_or("cardinality")?;
            if row.len() != fs.len() {
                return Err("result shape".into());
            }
            let mut total = 0usize;
            for (v, f) in row.iter().zip(&fs) {
                if let Some(b) = v {
                    let n = match f {
                        Format::Blob => b
                            .len()
                            .checked_mul(2)
                            .and_then(|n| n.checked_add(2))
                            .ok_or("result size")?,
                        Format::Text => b.len(),
                    };
                    total = total.checked_add(n).ok_or("result size")?;
                    if total > 1048576 {
                        return Err("result cap".into());
                    }
                }
            }
            for (v, f) in row.iter_mut().zip(fs) {
                if let (Some(b), Format::Blob) = (v, f) {
                    *b = Binary::new(b).map_err(|_| "binary result")?.to_bind_bytes();
                }
            }
            M::from_row(&row)
                .map(Some)
                .map_err(|_| String::from("decode"))
        })();
        match result {
            Ok(model) => {
                if standalone {
                    control(c, "COMMIT")?;
                }
                Ok(model)
            }
            Err(e) => {
                if standalone {
                    let _ = control(c, "ROLLBACK");
                }
                Err(e)
            }
        }
    }

    pub fn find<M: Model, T: BindValue>(
        &self,
        table: Table<M>,
        key: Column<M, T>,
        value: &T,
    ) -> Result<Option<M>, String> {
        self.find_inner(table, key, value, None)
    }
    fn find_inner<M: Model, T: BindValue>(
        &self,
        table: Table<M>,
        key: Column<M, T>,
        value: &T,
        provided: Option<&mut Connection>,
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
        let sql = format!("SELECT {names} FROM main.\"{name}\" WHERE \"{key_name}\"=?1 LIMIT 2");
        let formats = columns
            .iter()
            .map(|n| M::field_transport_kind(n))
            .collect::<Vec<_>>();
        let raw = match &typed {
            TransportValue::Text(Some(b)) => b,
            _ => return Err("key transport".into()),
        };
        let fs = formats
            .iter()
            .map(|f| {
                if *f == TransportKind::Binary {
                    Format::Blob
                } else {
                    Format::Text
                }
            })
            .collect::<Vec<_>>();
        let standalone = provided.is_none();
        let mut owned = if standalone {
            Some(Connection::open(self.path.as_bytes()).ok_or("open")?)
        } else {
            None
        };
        let c = match provided {
            Some(c) => c,
            None => owned.as_mut().ok_or("open")?,
        };
        let mut rows = c.blob_query(&sql, &[Value::Text(Some(raw))], &fs, 2)?;
        if rows.len() > 1 {
            return Err("multiple models for key".into());
        }
        match rows.pop() {
            None => Ok(None),
            Some(mut row) => {
                if row.len() != fs.len() {
                    return Err("result shape".into());
                }
                let mut total = 0usize;
                for (v, f) in row.iter().zip(&fs) {
                    if let Some(b) = v {
                        let n = if matches!(f, Format::Blob) {
                            b.len()
                                .checked_mul(2)
                                .and_then(|n| n.checked_add(2))
                                .ok_or("result size")?
                        } else {
                            b.len()
                        };
                        total = total.checked_add(n).ok_or("result size")?;
                        if total > 1048576 {
                            return Err("result cap".into());
                        }
                    }
                }
                for (v, f) in row.iter_mut().zip(fs) {
                    if let (Some(b), Format::Blob) = (v, f) {
                        *b = Binary::new(b).map_err(|_| "binary result")?.to_bind_bytes();
                    }
                }
                M::from_row(&row)
                    .map(Some)
                    .map_err(|_| String::from("decode"))
            }
        }
    }
}

// Fixed metadata SQL only. The private unscoped prepare admits informational
// PRAGMA virtual tables; the table name remains a separate bound value.
fn require_rowid_key(c: &mut Connection, table: &str) -> Result<(), String> {
    for (sql,expected) in [
  ("SELECT COUNT(*) FROM pragma_table_info(?1,'main') WHERE pk>0",b"1".as_slice()),
  ("SELECT COUNT(*) FROM pragma_table_info(?1,'main') WHERE name='id' COLLATE NOCASE AND type='INTEGER' COLLATE NOCASE AND pk=1",b"1".as_slice()),
  ("SELECT COUNT(*) FROM pragma_index_list(?1,'main') WHERE origin='pk'",b"0".as_slice())
 ] {
  let stmt=c.prepare_mode(sql.as_bytes(),false).ok_or("key metadata prepare")?;
  if boundary::ps_bind(stmt.id,1,table.as_bytes(),0)!=0||boundary::ps_step(stmt.id)!=2{return Err("key metadata".into());}
  let mut bytes=vec![0;32];let mut copied=0;
  if boundary::ps_copy(stmt.id,0,&mut bytes,&mut copied)!=0||copied>bytes.len(){return Err("key metadata copy".into());}
  bytes.truncate(copied);if bytes!=expected||boundary::ps_step(stmt.id)!=3{return Err("canonical INTEGER primary key required".into());}
 }
    Ok(())
}

pub struct TypedSqliteTransaction {
    database: TypedSqlite,
    connection: Connection,
    poisoned: bool,
    finished: bool,
}
impl TypedSqliteTransaction {
    fn usable(&self) -> Result<(), String> {
        if self.poisoned || self.finished {
            Err("unusable transaction".into())
        } else {
            Ok(())
        }
    }
    pub fn insert<M: Model>(&mut self, change: Insert<M>) -> Result<M, String> {
        self.usable()?;
        self.poisoned = true;
        let result = self
            .database
            .insert_inner(change, Some(&mut self.connection));
        if result.is_ok() {
            self.poisoned = false;
        }
        result
    }
    pub fn update_with_key<M: Entity>(
        &mut self,
        change: Update<M>,
        key: Column<M, Id>,
    ) -> Result<Option<M>, String> {
        self.usable()?;
        self.poisoned = true;
        let result = self
            .database
            .update_with_key_inner(change, key, Some(&mut self.connection));
        if result.is_ok() {
            self.poisoned = false;
        }
        result
    }
    pub fn find<M: Model, T: BindValue>(
        &mut self,
        table: Table<M>,
        key: Column<M, T>,
        value: &T,
    ) -> Result<Option<M>, String> {
        self.usable()?;
        self.poisoned = true;
        let result = self
            .database
            .find_inner(table, key, value, Some(&mut self.connection));
        if result.is_ok() {
            self.poisoned = false;
        }
        result
    }
    pub fn commit(mut self) -> Result<(), String> {
        self.usable()?;
        control(&mut self.connection, "COMMIT")?;
        self.finished = true;
        Ok(())
    }
    pub fn rollback(mut self) -> Result<(), String> {
        if self.finished {
            return Err("finished transaction".into());
        }
        control(&mut self.connection, "ROLLBACK")?;
        self.finished = true;
        Ok(())
    }
}
impl Drop for TypedSqliteTransaction {
    fn drop(&mut self) {
        if !self.finished {
            let _ = control(&mut self.connection, "ROLLBACK");
            self.finished = true;
        }
    }
}
