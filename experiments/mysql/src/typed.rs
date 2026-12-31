//! Explicit insert-only model path, separate from legacy generic dispatch.
use crate::{raw_blob::RawParam, Connection};
use pack_db::*;
pub struct TypedMysql {
    port: u16,
}
impl TypedMysql {
    pub fn open(port: u16) -> Result<Self, String> {
        Connection::open(port).map_err(|e| format!("{e:?}"))?;
        Ok(Self { port })
    }
    pub fn insert_with_key<M: Entity>(
        &self,
        change: Insert<M>,
        key: Column<M, Id>,
    ) -> Result<M, String> {
        self.insert_on(change, key, None)
    }
    fn insert_on<M: Entity>(
        &self,
        change: Insert<M>,
        key: Column<M, Id>,
        provided: Option<&mut Connection>,
    ) -> Result<M, String> {
        let table = M::table().map_err(|e| format!("{e:?}"))?;
        let (schema, name, columns, key_name) = table
            .key_read_metadata(&key)
            .map_err(|e| format!("{e:?}"))?;
        let statement = change.statement().map_err(|e| format!("{e:?}"))?;
        let d = statement.descriptor().ok_or("unsupported insert options")?;
        if schema != "public"
            || key_name != "id"
            || d.schema != schema
            || d.table != name
            || d.columns != columns
            || d.kind != WriteKind::Insert
            || d.generated_id
            || d.increment.is_some()
            || !d.equalities.is_empty()
            || !d.transport_equalities.is_empty()
            || d.assignments.is_empty()
            || d.assignments.len() != d.transport_assignments.len()
            || d.result_formats.len() != columns.len()
        {
            return Err("unsupported insert shape".into());
        }
        let mut params = Vec::new();
        let mut names = Vec::new();
        let mut slots: Vec<String> = Vec::new();
        let mut identity = None;
        for ((n, value), (old_name, old)) in d.transport_assignments.iter().zip(&d.assignments) {
            if matches!(value,TransportValue::Text(Some(b)) if b.len()>8192)
                || matches!(value,TransportValue::Binary(Some(b)) if b.len()>4095)
            {
                return Err("binding limit".into());
            }
            if n != old_name
                || value
                    .clone()
                    .into_text(TextEncoding::PostgresBinaryHex)
                    .map_err(|_| "invalid transport")?
                    != *old
            {
                return Err("invalid transport".into());
            }
            if *n == key_name {
                if let TransportValue::Text(Some(bytes)) = value {
                    let id = Id::parse(bytes).ok_or("invalid Id")?;
                    if id.to_bind_bytes() != *bytes {
                        return Err("noncanonical Id".into());
                    }
                    identity = Some(bytes.clone());
                } else {
                    return Err("explicit nonbinary Id required".into());
                }
            }
            names.push(format!("`{n}`"));
            match value {
                TransportValue::Text(None) | TransportValue::Binary(None) => {
                    slots.push("NULL".into())
                }
                TransportValue::Text(Some(v)) => {
                    params.push(RawParam::Text(Some(v.clone())));
                    slots.push("?".into());
                }
                TransportValue::Binary(Some(v)) => {
                    if v.len() > 4095 {
                        return Err("binary limit".into());
                    }
                    params.push(RawParam::Blob(Some(v.clone())));
                    slots.push("?".into());
                }
            }
        }
        if params.len() > 16 {
            return Err("parameter cap".into());
        }
        let id = identity.ok_or("explicit Id assignment required")?;
        let sql = format!(
            "INSERT INTO `{schema}`.`{name}` ({}) VALUES ({})",
            names.join(","),
            slots.join(",")
        );
        if sql.len() > 8192 {
            return Err("SQL limit".into());
        }
        for column in columns {
            if format!("SELECT `{column}` FROM `{schema}`.`{name}` WHERE `{key_name}`=?").len()
                > 8192
            {
                return Err("SQL limit".into());
            }
        }
        let owns = provided.is_none();
        let mut owned;
        let c = match provided {
            Some(c) => c,
            None => {
                owned = Connection::open(self.port).map_err(|e| format!("{e:?}"))?;
                &mut owned
            }
        };
        if owns {
            c.control(0).map_err(|e| format!("{e:?}"))?;
        }
        let result = (|| {
            let metadata = [Some(schema.as_bytes()), Some(name.as_bytes())];
            if c.scalar("SELECT ENGINE FROM information_schema.TABLES WHERE TABLE_SCHEMA=? AND TABLE_NAME=?",&metadata).map_err(|e|format!("{e:?}"))?!=Some(b"InnoDB".to_vec()){return Err("InnoDB table required".into());}
            if c.scalar("SELECT CONCAT(COUNT(*),':',COALESCE(MIN(COLUMN_NAME),'')) FROM information_schema.STATISTICS WHERE TABLE_SCHEMA=? AND TABLE_NAME=? AND INDEX_NAME='PRIMARY'",&metadata).map_err(|e|format!("{e:?}"))?!=Some(b"1:id".to_vec()){return Err("single-column id primary key required".into());}
            if c.scalar("SELECT COUNT(*) FROM information_schema.COLUMNS WHERE TABLE_SCHEMA=? AND TABLE_NAME=? AND COLUMN_NAME='id' AND DATA_TYPE='bigint' AND COLUMN_TYPE NOT LIKE '%unsigned%'",&metadata).map_err(|e|format!("{e:?}"))?!=Some(b"1".to_vec()){return Err("signed BIGINT id column required".into());}
            if c.scalar("SELECT COUNT(*) FROM information_schema.TRIGGERS WHERE TRIGGER_SCHEMA=? AND EVENT_OBJECT_TABLE=?",&metadata).map_err(|e|format!("{e:?}"))?!=Some(b"0".to_vec()){return Err("trigger-free table required".into());}
            c.execute_raw(&sql, &params).map_err(|e| format!("{e:?}"))?;
            let mut row = Vec::new();
            let mut total = 0usize;
            for (column, kind) in columns.iter().zip(&d.result_formats) {
                let read =
                    format!("SELECT `{column}` FROM `{schema}`.`{name}` WHERE `{key_name}`=?");
                if read.len() > 8192 {
                    return Err("SQL limit".into());
                }
                let value = match kind {
                    TransportKind::Text => c
                        .scalar(&read, &[Some(id.as_slice())])
                        .map_err(|e| format!("{e:?}"))?,
                    TransportKind::Binary => c
                        .blob_scalar(&read, &[RawParam::Text(Some(id.clone()))])
                        .map_err(|e| format!("{e:?}"))?
                        .map(|b| Binary::new(&b).map(|v| v.to_bind_bytes()))
                        .transpose()
                        .map_err(|_| "binary result")?,
                };
                if *column == key_name && value.as_ref() != Some(&id) {
                    return Err("identity readback mismatch".into());
                }
                if *kind == TransportKind::Text && value.as_ref().is_some_and(|v| v.len() > 8192) {
                    return Err("text result cap".into());
                }
                if let Some(v) = &value {
                    total = total.checked_add(v.len()).ok_or("result size")?;
                    if total > 1048576 {
                        return Err("result cap".into());
                    }
                }
                row.push(value);
            }
            M::from_row(&row).map_err(|e| format!("{e:?}"))
        })();
        if !owns {
            return result;
        }
        match result {
            Ok(model) => {
                c.control(1).map_err(|e| format!("{e:?}"))?;
                Ok(model)
            }
            Err(e) => {
                let _ = c.control(2);
                Err(e)
            }
        }
    }
}

impl TypedMysql {
    /// Read one model under a current row lock. Schema and key requirements match insert_with_key.
    pub fn find<M: Entity>(
        &self,
        table: Table<M>,
        key: Column<M, Id>,
        value: &Id,
    ) -> Result<Option<M>, String> {
        self.find_on(table, key, value, None)
    }
    fn find_on<M: Entity>(
        &self,
        table: Table<M>,
        key: Column<M, Id>,
        value: &Id,
        provided: Option<&mut Connection>,
    ) -> Result<Option<M>, String> {
        let (schema, name, columns, key_name) = table
            .key_read_metadata(&key)
            .map_err(|e| format!("{e:?}"))?;
        let declared = M::table().map_err(|e| format!("{e:?}"))?;
        if schema != "public"
            || key_name != "id"
            || declared
                .key_read_metadata(&key)
                .map_err(|e| format!("{e:?}"))?
                != (schema, name, columns, key_name)
        {
            return Err("unsupported read shape".into());
        }
        let id = value.to_bind_bytes();
        if Id::parse(&id).map(|v| v.to_bind_bytes()) != Some(id.clone()) {
            return Err("invalid Id".into());
        }
        let first = format!(
            "SELECT `{key_name}` FROM `{schema}`.`{name}` WHERE `{key_name}`=? LIMIT 2 FOR UPDATE"
        );
        if first.len() > 8192 {
            return Err("SQL limit".into());
        }
        for column in columns {
            if format!("SELECT `{column}` FROM `{schema}`.`{name}` WHERE `{key_name}`=? FOR UPDATE")
                .len()
                > 8192
            {
                return Err("SQL limit".into());
            }
        }
        let owns = provided.is_none();
        let mut owned;
        let c = match provided {
            Some(c) => c,
            None => {
                owned = Connection::open(self.port).map_err(|e| format!("{e:?}"))?;
                &mut owned
            }
        };
        if owns {
            c.control(0).map_err(|e| format!("{e:?}"))?;
        }
        let result = (|| {
            let metadata = [Some(schema.as_bytes()), Some(name.as_bytes())];
            if c.scalar("SELECT ENGINE FROM information_schema.TABLES WHERE TABLE_SCHEMA=? AND TABLE_NAME=?",&metadata).map_err(|e|format!("{e:?}"))?!=Some(b"InnoDB".to_vec()){return Err("InnoDB table required".into());}
            if c.scalar("SELECT CONCAT(COUNT(*),':',COALESCE(MIN(COLUMN_NAME),'')) FROM information_schema.STATISTICS WHERE TABLE_SCHEMA=? AND TABLE_NAME=? AND INDEX_NAME='PRIMARY'",&metadata).map_err(|e|format!("{e:?}"))?!=Some(b"1:id".to_vec()){return Err("single-column id primary key required".into());}
            if c.scalar("SELECT COUNT(*) FROM information_schema.COLUMNS WHERE TABLE_SCHEMA=? AND TABLE_NAME=? AND COLUMN_NAME='id' AND DATA_TYPE='bigint' AND COLUMN_TYPE NOT LIKE '%unsigned%'",&metadata).map_err(|e|format!("{e:?}"))?!=Some(b"1".to_vec()){return Err("signed BIGINT id column required".into());}
            if c.scalar("SELECT COUNT(*) FROM information_schema.TRIGGERS WHERE TRIGGER_SCHEMA=? AND EVENT_OBJECT_TABLE=?",&metadata).map_err(|e|format!("{e:?}"))?!=Some(b"0".to_vec()){return Err("trigger-free table required".into());}

            let locked = c
                .rows(&first, &[Some(id.as_slice())], 2)
                .map_err(|e| format!("{e:?}"))?;
            if locked.is_empty() {
                return Ok(None);
            }
            if locked.len() != 1 || locked[0].len() != 1 || locked[0][0].as_ref() != Some(&id) {
                return Err("identity lock mismatch".into());
            }
            let mut row = Vec::new();
            let mut total = 0usize;
            for column in columns {
                let kind = M::field_transport_kind(column);
                let read = format!(
                    "SELECT `{column}` FROM `{schema}`.`{name}` WHERE `{key_name}`=? FOR UPDATE"
                );
                let cell = match kind {
                    TransportKind::Text => c
                        .scalar(&read, &[Some(id.as_slice())])
                        .map_err(|e| format!("{e:?}"))?,
                    TransportKind::Binary => c
                        .blob_scalar(&read, &[RawParam::Text(Some(id.clone()))])
                        .map_err(|e| format!("{e:?}"))?
                        .map(|b| Binary::new(&b).map(|v| v.to_bind_bytes()))
                        .transpose()
                        .map_err(|_| "binary result")?,
                };
                if *column == key_name && cell.as_ref() != Some(&id) {
                    return Err("identity readback mismatch".into());
                }
                if kind == TransportKind::Text && cell.as_ref().is_some_and(|v| v.len() > 8192) {
                    return Err("text result cap".into());
                }
                if let Some(v) = &cell {
                    total = total.checked_add(v.len()).ok_or("result size")?;
                    if total > 1048576 {
                        return Err("result cap".into());
                    }
                }
                row.push(cell);
            }
            M::from_row(&row).map(Some).map_err(|e| format!("{e:?}"))
        })();
        if !owns {
            return result;
        }
        match result {
            Ok(model) => {
                c.control(2).map_err(|e| format!("{e:?}"))?;
                Ok(model)
            }
            Err(e) => {
                let _ = c.control(2);
                Err(e)
            }
        }
    }
}

impl TypedMysql {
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
        provided: Option<&mut Connection>,
    ) -> Result<Option<M>, String> {
        let table = M::table().map_err(|e| format!("{e:?}"))?;
        let (schema, name, columns, key_name) = table
            .key_read_metadata(&key)
            .map_err(|e| format!("{e:?}"))?;
        let statement = change.statement().map_err(|e| format!("{e:?}"))?;
        let d = statement.descriptor().ok_or("unsupported update options")?;
        if schema != "public"
            || key_name != "id"
            || d.schema != schema
            || d.table != name
            || d.columns != columns
            || d.kind != WriteKind::Update
            || d.generated_id
            || d.increment.is_some()
            || d.equalities.len() != 1
            || d.transport_equalities.len() != 1
            || d.assignments.is_empty()
            || d.assignments.len() != d.transport_assignments.len()
            || d.result_formats.len() != columns.len()
        {
            return Err("unsupported update shape".into());
        }
        let mut params = Vec::new();
        let mut names = Vec::new();
        let mut slots: Vec<String> = Vec::new();
        let ((scope, id), (typed_scope, typed_id)) = (&d.equalities[0], &d.transport_equalities[0]);
        if *scope != key_name
            || scope != typed_scope
            || !matches!(typed_id,TransportValue::Text(Some(bytes)) if bytes==id)
            || Id::parse(id).map(|v| v.to_bind_bytes()) != Some(id.clone())
        {
            return Err("explicit canonical Id scope required".into());
        }
        let id = id.clone();
        for ((n, value), (old_name, old)) in d.transport_assignments.iter().zip(&d.assignments) {
            if matches!(value,TransportValue::Text(Some(b)) if b.len()>8192)
                || matches!(value,TransportValue::Binary(Some(b)) if b.len()>4095)
            {
                return Err("binding limit".into());
            }
            if n != old_name
                || value
                    .clone()
                    .into_text(TextEncoding::PostgresBinaryHex)
                    .map_err(|_| "invalid transport")?
                    != *old
            {
                return Err("invalid transport".into());
            }
            if *n == key_name {
                return Err("key mutation unsupported".into());
            }
            names.push(format!("`{n}`"));
            match value {
                TransportValue::Text(None) | TransportValue::Binary(None) => {
                    slots.push("NULL".into())
                }
                TransportValue::Text(Some(v)) => {
                    params.push(RawParam::Text(Some(v.clone())));
                    slots.push("?".into());
                }
                TransportValue::Binary(Some(v)) => {
                    if v.len() > 4095 {
                        return Err("binary limit".into());
                    }
                    params.push(RawParam::Blob(Some(v.clone())));
                    slots.push("?".into());
                }
            }
        }
        params.push(RawParam::Text(Some(id.clone())));
        if params.len() > 16 {
            return Err("parameter cap".into());
        }
        let setters = names
            .iter()
            .zip(&slots)
            .map(|(n, v)| format!("{n}={v}"))
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!("UPDATE `{schema}`.`{name}` SET {setters} WHERE `{key_name}`=?");
        let probe = format!(
            "SELECT `{key_name}` FROM `{schema}`.`{name}` WHERE `{key_name}`=? LIMIT 2 FOR UPDATE"
        );
        if probe.len() > 8192 {
            return Err("SQL limit".into());
        }
        if sql.len() > 8192 {
            return Err("SQL limit".into());
        }
        for column in columns {
            if format!("SELECT `{column}` FROM `{schema}`.`{name}` WHERE `{key_name}`=? FOR UPDATE")
                .len()
                > 8192
            {
                return Err("SQL limit".into());
            }
        }
        let owns = provided.is_none();
        let mut owned;
        let c = match provided {
            Some(c) => c,
            None => {
                owned = Connection::open(self.port).map_err(|e| format!("{e:?}"))?;
                &mut owned
            }
        };
        if owns {
            c.control(0).map_err(|e| format!("{e:?}"))?;
        }
        let result = (|| {
            let metadata = [Some(schema.as_bytes()), Some(name.as_bytes())];
            if c.scalar("SELECT ENGINE FROM information_schema.TABLES WHERE TABLE_SCHEMA=? AND TABLE_NAME=?",&metadata).map_err(|e|format!("{e:?}"))?!=Some(b"InnoDB".to_vec()){return Err("InnoDB table required".into());}
            if c.scalar("SELECT CONCAT(COUNT(*),':',COALESCE(MIN(COLUMN_NAME),'')) FROM information_schema.STATISTICS WHERE TABLE_SCHEMA=? AND TABLE_NAME=? AND INDEX_NAME='PRIMARY'",&metadata).map_err(|e|format!("{e:?}"))?!=Some(b"1:id".to_vec()){return Err("single-column id primary key required".into());}
            if c.scalar("SELECT COUNT(*) FROM information_schema.COLUMNS WHERE TABLE_SCHEMA=? AND TABLE_NAME=? AND COLUMN_NAME='id' AND DATA_TYPE='bigint' AND COLUMN_TYPE NOT LIKE '%unsigned%'",&metadata).map_err(|e|format!("{e:?}"))?!=Some(b"1".to_vec()){return Err("signed BIGINT id column required".into());}
            if c.scalar("SELECT COUNT(*) FROM information_schema.TRIGGERS WHERE TRIGGER_SCHEMA=? AND EVENT_OBJECT_TABLE=?",&metadata).map_err(|e|format!("{e:?}"))?!=Some(b"0".to_vec()){return Err("trigger-free table required".into());}
            let locked = c
                .rows(&probe, &[Some(id.as_slice())], 2)
                .map_err(|e| format!("{e:?}"))?;
            if locked.is_empty() {
                return Ok(None);
            }
            if locked.len() != 1 || locked[0].len() != 1 || locked[0][0].as_ref() != Some(&id) {
                return Err("identity lock mismatch".into());
            }
            c.execute_raw(&sql, &params).map_err(|e| format!("{e:?}"))?;
            let mut row = Vec::new();
            let mut total = 0usize;
            for (column, kind) in columns.iter().zip(&d.result_formats) {
                let read = format!(
                    "SELECT `{column}` FROM `{schema}`.`{name}` WHERE `{key_name}`=? FOR UPDATE"
                );
                if read.len() > 8192 {
                    return Err("SQL limit".into());
                }
                let value = match kind {
                    TransportKind::Text => c
                        .scalar(&read, &[Some(id.as_slice())])
                        .map_err(|e| format!("{e:?}"))?,
                    TransportKind::Binary => c
                        .blob_scalar(&read, &[RawParam::Text(Some(id.clone()))])
                        .map_err(|e| format!("{e:?}"))?
                        .map(|b| Binary::new(&b).map(|v| v.to_bind_bytes()))
                        .transpose()
                        .map_err(|_| "binary result")?,
                };
                if *column == key_name && value.as_ref() != Some(&id) {
                    return Err("identity readback mismatch".into());
                }
                if *kind == TransportKind::Text && value.as_ref().is_some_and(|v| v.len() > 8192) {
                    return Err("text result cap".into());
                }
                if let Some(v) = &value {
                    total = total.checked_add(v.len()).ok_or("result size")?;
                    if total > 1048576 {
                        return Err("result cap".into());
                    }
                }
                row.push(value);
            }
            M::from_row(&row).map(Some).map_err(|e| format!("{e:?}"))
        })();
        if !owns {
            return result;
        }
        match result {
            Ok(model) => {
                c.control(1).map_err(|e| format!("{e:?}"))?;
                Ok(model)
            }
            Err(e) => {
                let _ = c.control(2);
                Err(e)
            }
        }
    }
}

/// Single-connection typed transaction, no raw SQL or nested scopes.
pub struct TypedMysqlTransaction {
    owner: TypedMysql,
    connection: Connection,
    poisoned: bool,
    finished: bool,
}
impl TypedMysql {
    pub fn begin(&self) -> Result<TypedMysqlTransaction, String> {
        let mut connection = Connection::open(self.port).map_err(|e| format!("{e:?}"))?;
        connection.control(0).map_err(|e| format!("{e:?}"))?;
        if !connection.tx_active().map_err(|e| format!("{e:?}"))? {
            return Err("transaction not active".into());
        }
        Ok(TypedMysqlTransaction {
            owner: TypedMysql { port: self.port },
            connection,
            poisoned: false,
            finished: false,
        })
    }
}
impl TypedMysqlTransaction {
    fn run<T>(
        &mut self,
        op: impl FnOnce(&TypedMysql, &mut Connection) -> Result<T, String>,
    ) -> Result<T, String> {
        if self.poisoned || self.finished {
            return Err("typed transaction poisoned or finished".into());
        }
        self.poisoned = true;
        if !self.connection.tx_active().map_err(|e| format!("{e:?}"))? {
            return Err("transaction no longer active".into());
        }
        let result = op(&self.owner, &mut self.connection);
        if result.is_ok() {
            if !self.connection.tx_active().map_err(|e| format!("{e:?}"))? {
                return Err("transaction no longer active".into());
            }
            self.poisoned = false;
        }
        result
    }
    pub fn insert_with_key<M: Entity>(
        &mut self,
        change: Insert<M>,
        key: Column<M, Id>,
    ) -> Result<M, String> {
        self.run(|db, c| db.insert_on(change, key, Some(c)))
    }
    pub fn update_with_key<M: Entity>(
        &mut self,
        change: Update<M>,
        key: Column<M, Id>,
    ) -> Result<Option<M>, String> {
        self.run(|db, c| db.update_on(change, key, Some(c)))
    }
    pub fn find<M: Entity>(
        &mut self,
        table: Table<M>,
        key: Column<M, Id>,
        value: &Id,
    ) -> Result<Option<M>, String> {
        self.run(|db, c| db.find_on(table, key, value, Some(c)))
    }
    pub fn commit(mut self) -> Result<(), String> {
        if self.poisoned {
            return Err("typed transaction poisoned".into());
        }
        if !self.connection.tx_active().map_err(|e| format!("{e:?}"))? {
            return Err("transaction no longer active".into());
        }
        self.connection.control(1).map_err(|e| format!("{e:?}"))?;
        self.finished = true;
        Ok(())
    }
    pub fn rollback(mut self) -> Result<(), String> {
        if self.connection.tx_active().map_err(|e| format!("{e:?}"))? {
            self.connection.control(2).map_err(|e| format!("{e:?}"))?;
        }
        self.finished = true;
        Ok(())
    }
}
impl Drop for TypedMysqlTransaction {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.connection.control(2);
        }
    }
}
