//! Explicit insert-only model path, separate from legacy generic dispatch.
mod blob_boundary;
mod boundary;
mod tx_boundary;
use blob_boundary::*;
use boundary::*;
enum RawParam {
    Text(Option<Vec<u8>>),
    Blob(Option<Vec<u8>>),
}

use pack_db::*;
pub struct TypedMysql {
    port: u16,
}
impl TypedMysql {
    pub fn open(port: u16) -> Result<Self, String> {
        if port == 0 {
            return Err("invalid port".into());
        }
        Connection::open(port as u32).ok_or("open")?;
        Ok(Self { port })
    }
    pub fn begin(&self) -> Result<TypedMysqlTransaction, String> {
        let mut connection = Connection::open(self.port as u32).ok_or("open")?;
        connection.ctl(0)?;
        if tx_boundary::mn_tx_active(connection.id) != 1 {
            let _ = connection.ctl(2);
            return Err("active transaction required".into());
        }
        Ok(TypedMysqlTransaction {
            database: TypedMysql { port: self.port },
            connection,
            poisoned: false,
            finished: false,
            _thread: std::marker::PhantomData,
        })
    }
    pub fn insert_with_key<M: Entity>(
        &self,
        change: Insert<M>,
        key: Column<M, Id>,
    ) -> Result<M, String> {
        self.insert_with_key_inner(change, key, None)
    }
    fn insert_with_key_inner<M: Entity>(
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
            if matches!(value,TransportValue::Text(Some(b)) if b.len()>8192) {
                return Err("text limit".into());
            }
            if matches!(value,TransportValue::Binary(Some(b)) if b.len()>4095) {
                return Err("binary limit".into());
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
            if format!("SELECT (`{column}` IS NULL) FROM `{schema}`.`{name}` WHERE `{key_name}`=?")
                .len()
                > 8192
            {
                return Err("SQL limit".into());
            }
            if format!("SELECT `{column}` FROM `{schema}`.`{name}` WHERE `{key_name}`=?").len()
                > 8192
            {
                return Err("SQL limit".into());
            }
        }
        let standalone = provided.is_none();
        let mut owned = if standalone {
            Some(Connection::open(self.port as u32).ok_or("open")?)
        } else {
            None
        };
        let c = match provided {
            Some(c) => c,
            None => owned.as_mut().ok_or("open")?,
        };
        if standalone {
            c.ctl(0)?;
        }
        let result = (|| {
            let metadata = [Some(schema.as_bytes()), Some(name.as_bytes())];
            if c.text("SELECT ENGINE FROM information_schema.TABLES WHERE TABLE_SCHEMA=? AND TABLE_NAME=?",&metadata)?!=Some(b"InnoDB".to_vec()){return Err("InnoDB table required".into());}
            if c.text("SELECT CONCAT(COUNT(*),':',COALESCE(MIN(COLUMN_NAME),'')) FROM information_schema.STATISTICS WHERE TABLE_SCHEMA=? AND TABLE_NAME=? AND INDEX_NAME='PRIMARY'",&metadata)?!=Some(b"1:id".to_vec()){return Err("single-column id primary key required".into());}
            if c.text("SELECT COUNT(*) FROM information_schema.COLUMNS WHERE TABLE_SCHEMA=? AND TABLE_NAME=? AND COLUMN_NAME='id' AND DATA_TYPE='bigint' AND COLUMN_TYPE NOT LIKE '%unsigned%'",&metadata)?!=Some(b"1".to_vec()){return Err("signed BIGINT id column required".into());}
            if c.text("SELECT COUNT(*) FROM information_schema.TRIGGERS WHERE TRIGGER_SCHEMA=? AND EVENT_OBJECT_TABLE=?",&metadata)?!=Some(b"0".to_vec()){return Err("trigger-free table required".into());}
            c.execute_raw(&sql, &params)?;
            let mut row = Vec::new();
            let mut total = 0usize;
            for (column, kind) in columns.iter().zip(&d.result_formats) {
                let read =
                    format!("SELECT `{column}` FROM `{schema}`.`{name}` WHERE `{key_name}`=?");
                let value = match kind {
                    TransportKind::Text => {
                        let probe=format!("SELECT (`{column}` IS NULL) FROM `{schema}`.`{name}` WHERE `{key_name}`=?");
                        if probe.len() > 8192 {
                            return Err("SQL limit".into());
                        }
                        match c.text(&probe, &[Some(id.as_slice())])? {
                            Some(v) if v == b"1" => None,
                            Some(v) if v == b"0" => c.text(&read, &[Some(id.as_slice())])?,
                            _ => return Err("NULL probe".into()),
                        }
                    }
                    TransportKind::Binary => c
                        .blob_scalar(&read, &[RawParam::Text(Some(id.clone()))])?
                        .map(|b| Binary::new(&b).map(|v| v.to_bind_bytes()))
                        .transpose()
                        .map_err(|_| "binary result")?,
                };
                if *column == key_name && value.as_ref() != Some(&id) {
                    return Err("identity readback mismatch".into());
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
        match result {
            Ok(model) => {
                if standalone {
                    c.ctl(1)?;
                }
                Ok(model)
            }
            Err(e) => {
                if standalone {
                    let _ = c.ctl(2);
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
            || d.equalities[0].0 != key_name
            || d.transport_equalities.len() != 1
            || d.transport_equalities[0].0 != key_name
            || d.assignments.is_empty()
            || d.assignments.len() != d.transport_assignments.len()
            || d.result_formats.len() != columns.len()
        {
            return Err("unsupported update shape".into());
        }
        let mut params = Vec::new();
        let mut names = Vec::new();
        let mut slots: Vec<String> = Vec::new();
        let id = d.equalities[0].1.clone();
        let parsed = Id::parse(&id).ok_or("invalid Id")?;
        if parsed.to_bind_bytes() != id
            || d.transport_equalities[0].1 != TransportValue::Text(Some(id.clone()))
        {
            return Err("invalid Id transport".into());
        }
        for ((n, value), (old_name, old)) in d.transport_assignments.iter().zip(&d.assignments) {
            if matches!(value,TransportValue::Text(Some(b)) if b.len()>8192) {
                return Err("text limit".into());
            }
            if matches!(value,TransportValue::Binary(Some(b)) if b.len()>4095) {
                return Err("binary limit".into());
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
        if params.len() > 16 {
            return Err("parameter cap".into());
        }

        if params.len() >= 16 {
            return Err("parameter cap".into());
        }
        params.push(RawParam::Text(Some(id.clone())));
        let assignments = names
            .iter()
            .zip(&slots)
            .map(|(n, v)| format!("{n}={v}"))
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!("UPDATE `{schema}`.`{name}` SET {assignments} WHERE `{key_name}`=?");
        let lock = format!(
            "SELECT `{key_name}` FROM `{schema}`.`{name}` WHERE `{key_name}`=? LIMIT 2 FOR UPDATE"
        );
        if lock.len() > 8192 {
            return Err("SQL limit".into());
        }
        if sql.len() > 8192 {
            return Err("SQL limit".into());
        }
        for column in columns {
            if format!("SELECT (`{column}` IS NULL) FROM `{schema}`.`{name}` WHERE `{key_name}`=? FOR UPDATE")
                .len()
                > 8192
            {
                return Err("SQL limit".into());
            }
            if format!("SELECT `{column}` FROM `{schema}`.`{name}` WHERE `{key_name}`=? FOR UPDATE")
                .len()
                > 8192
            {
                return Err("SQL limit".into());
            }
        }
        let standalone = provided.is_none();
        let mut owned = if standalone {
            Some(Connection::open(self.port as u32).ok_or("open")?)
        } else {
            None
        };
        let c = match provided {
            Some(c) => c,
            None => owned.as_mut().ok_or("open")?,
        };
        if standalone {
            c.ctl(0)?;
        }
        let result = (|| {
            let metadata = [Some(schema.as_bytes()), Some(name.as_bytes())];
            if c.text("SELECT ENGINE FROM information_schema.TABLES WHERE TABLE_SCHEMA=? AND TABLE_NAME=?",&metadata)?!=Some(b"InnoDB".to_vec()){return Err("InnoDB table required".into());}
            if c.text("SELECT CONCAT(COUNT(*),':',COALESCE(MIN(COLUMN_NAME),'')) FROM information_schema.STATISTICS WHERE TABLE_SCHEMA=? AND TABLE_NAME=? AND INDEX_NAME='PRIMARY'",&metadata)?!=Some(b"1:id".to_vec()){return Err("single-column id primary key required".into());}
            if c.text("SELECT COUNT(*) FROM information_schema.COLUMNS WHERE TABLE_SCHEMA=? AND TABLE_NAME=? AND COLUMN_NAME='id' AND DATA_TYPE='bigint' AND COLUMN_TYPE NOT LIKE '%unsigned%'",&metadata)?!=Some(b"1".to_vec()){return Err("signed BIGINT id column required".into());}
            if c.text("SELECT COUNT(*) FROM information_schema.TRIGGERS WHERE TRIGGER_SCHEMA=? AND EVENT_OBJECT_TABLE=?",&metadata)?!=Some(b"0".to_vec()){return Err("trigger-free table required".into());}
            if !c.locked_exists(&lock, &id)? {
                return Ok(None);
            }
            c.execute_raw(&sql, &params)?;
            let mut row = Vec::new();
            let mut total = 0usize;
            for (column, kind) in columns.iter().zip(&d.result_formats) {
                let read = format!(
                    "SELECT `{column}` FROM `{schema}`.`{name}` WHERE `{key_name}`=? FOR UPDATE"
                );
                let value = match kind {
                    TransportKind::Text => {
                        let probe=format!("SELECT (`{column}` IS NULL) FROM `{schema}`.`{name}` WHERE `{key_name}`=? FOR UPDATE");
                        if probe.len() > 8192 {
                            return Err("SQL limit".into());
                        }
                        match c.text(&probe, &[Some(id.as_slice())])? {
                            Some(v) if v == b"1" => None,
                            Some(v) if v == b"0" => c.text(&read, &[Some(id.as_slice())])?,
                            _ => return Err("NULL probe".into()),
                        }
                    }
                    TransportKind::Binary => c
                        .blob_scalar(&read, &[RawParam::Text(Some(id.clone()))])?
                        .map(|b| Binary::new(&b).map(|v| v.to_bind_bytes()))
                        .transpose()
                        .map_err(|_| "binary result")?,
                };
                if *column == key_name && value.as_ref() != Some(&id) {
                    return Err("identity readback mismatch".into());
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
        match result {
            Ok(model) => {
                if standalone {
                    c.ctl(1)?;
                }
                Ok(model)
            }
            Err(e) => {
                if standalone {
                    let _ = c.ctl(2);
                }
                Err(e)
            }
        }
    }

    pub fn find<M: Entity>(
        &self,
        table: Table<M>,
        key: Column<M, Id>,
        value: &Id,
    ) -> Result<Option<M>, String> {
        self.find_inner(table, key, value, None)
    }
    fn find_inner<M: Entity>(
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
        let probe = format!(
            "SELECT `{key_name}` FROM `{schema}`.`{name}` WHERE `{key_name}`=? LIMIT 2 FOR UPDATE"
        );
        if probe.len() > 8192 {
            return Err("SQL limit".into());
        }
        for column in columns {
            for sql in [format!("SELECT `{column}` FROM `{schema}`.`{name}` WHERE `{key_name}`=? FOR UPDATE"),format!("SELECT (`{column}` IS NULL) FROM `{schema}`.`{name}` WHERE `{key_name}`=? FOR UPDATE")]{if sql.len()>8192{return Err("SQL limit".into());}}
        }
        let formats = columns
            .iter()
            .map(|n| M::field_transport_kind(n))
            .collect::<Vec<_>>();
        let standalone = provided.is_none();
        let mut owned = if standalone {
            Some(Connection::open(self.port as u32).ok_or("open")?)
        } else {
            None
        };
        let c = match provided {
            Some(c) => c,
            None => owned.as_mut().ok_or("open")?,
        };
        if standalone {
            c.ctl(0)?;
        }
        let result = (|| {
            let metadata = [Some(schema.as_bytes()), Some(name.as_bytes())];
            if c.text("SELECT ENGINE FROM information_schema.TABLES WHERE TABLE_SCHEMA=? AND TABLE_NAME=?",&metadata)?!=Some(b"InnoDB".to_vec()){return Err("InnoDB table required".into());}
            if c.text("SELECT CONCAT(COUNT(*),':',COALESCE(MIN(COLUMN_NAME),'')) FROM information_schema.STATISTICS WHERE TABLE_SCHEMA=? AND TABLE_NAME=? AND INDEX_NAME='PRIMARY'",&metadata)?!=Some(b"1:id".to_vec()){return Err("single-column id primary key required".into());}
            if c.text("SELECT COUNT(*) FROM information_schema.COLUMNS WHERE TABLE_SCHEMA=? AND TABLE_NAME=? AND COLUMN_NAME='id' AND DATA_TYPE='bigint' AND COLUMN_TYPE NOT LIKE '%unsigned%'",&metadata)?!=Some(b"1".to_vec()){return Err("signed BIGINT id column required".into());}
            if c.text("SELECT COUNT(*) FROM information_schema.TRIGGERS WHERE TRIGGER_SCHEMA=? AND EVENT_OBJECT_TABLE=?",&metadata)?!=Some(b"0".to_vec()){return Err("trigger-free table required".into());}
            if !c.locked_exists(&probe, &id)? {
                return Ok(None);
            }
            let mut row = Vec::new();
            let mut total = 0usize;
            for (column, kind) in columns.iter().zip(&formats) {
                let read = format!(
                    "SELECT `{column}` FROM `{schema}`.`{name}` WHERE `{key_name}`=? FOR UPDATE"
                );
                let value = match kind {
                    TransportKind::Text => {
                        let probe=format!("SELECT (`{column}` IS NULL) FROM `{schema}`.`{name}` WHERE `{key_name}`=? FOR UPDATE");
                        if probe.len() > 8192 {
                            return Err("SQL limit".into());
                        }
                        match c.text(&probe, &[Some(id.as_slice())])? {
                            Some(v) if v == b"1" => None,
                            Some(v) if v == b"0" => c.text(&read, &[Some(id.as_slice())])?,
                            _ => return Err("NULL probe".into()),
                        }
                    }
                    TransportKind::Binary => c
                        .blob_scalar(&read, &[RawParam::Text(Some(id.clone()))])?
                        .map(|b| Binary::new(&b).map(|v| v.to_bind_bytes()))
                        .transpose()
                        .map_err(|_| "binary result")?,
                };
                if *column == key_name && value.as_ref() != Some(&id) {
                    return Err("identity readback mismatch".into());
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
        match result {
            Ok(model) => {
                if standalone {
                    c.ctl(2)?;
                }
                Ok(model)
            }
            Err(e) => {
                if standalone {
                    let _ = c.ctl(2);
                }
                Err(e)
            }
        }
    }
}

impl Connection {
    fn ctl(&mut self, n: u32) -> Result<(), String> {
        if self.raw_control(n) {
            Ok(())
        } else {
            Err("control".into())
        }
    }
    fn bind_raw(&mut self, sql: &str, p: &[RawParam]) -> Result<(), String> {
        if sql.len() > 8192 {
            return Err("SQL limit".into());
        }
        if p.len() > 16 {
            return Err("parameter cap".into());
        }
        if mn_prepare(self.id, sql.as_bytes()) != 0 {
            return Err("prepare".into());
        }
        for (i, v) in p.iter().enumerate() {
            let rc = match v {
                RawParam::Text(Some(b)) => mn_bind(self.id, i as u32, b),
                RawParam::Blob(Some(b)) => {
                    if b.len() > 4095 {
                        return Err("binary limit".into());
                    }
                    mn_bind_blob(self.id, i as u32, b, 0)
                }
                _ => return Err("NULL binding unsupported".into()),
            };
            if rc != 0 {
                return Err("bind".into());
            }
        }
        if mn_execute(self.id) != 0 {
            return Err("execute".into());
        }
        Ok(())
    }
    fn execute_raw(&mut self, sql: &str, p: &[RawParam]) -> Result<(), String> {
        self.bind_raw(sql, p)
    }
    fn text(&mut self, sql: &str, p: &[Option<&[u8]>]) -> Result<Option<Vec<u8>>, String> {
        let args = p
            .iter()
            .map(|v| RawParam::Text(v.map(|b| b.to_vec())))
            .collect::<Vec<_>>();
        self.bind_raw(sql, &args)?;
        let mut out = vec![0; 8192];
        let mut n = 0;
        match mn_scalar(self.id, &mut out, &mut n) {
            0 => {
                if n > out.len() {
                    return Err("length".into());
                }
                out.truncate(n);
                Ok(Some(out))
            }
            _ => Err("scalar".into()),
        }
    }
    fn blob_scalar(&mut self, sql: &str, p: &[RawParam]) -> Result<Option<Vec<u8>>, String> {
        self.bind_raw(sql, p)?;
        let mut out = vec![0; 4095];
        let mut n = 0;
        match mn_blob(self.id, &mut out, &mut n) {
            0 => {
                if n > out.len() {
                    return Err("length".into());
                }
                out.truncate(n);
                Ok(Some(out))
            }
            4 => Ok(None),
            _ => Err("blob".into()),
        }
    }
}

impl Connection {
    fn locked_exists(&mut self, sql: &str, id: &[u8]) -> Result<bool, String> {
        self.bind_raw(sql, &[RawParam::Text(Some(id.to_vec()))])?;
        let mut out = vec![0u8; 64];
        let mut n = 0;
        if mn_rows(self.id, &mut out, &mut n, 2) != 0 || n > out.len() {
            return Err("row probe".into());
        }
        out.truncate(n);
        fn word(b: &[u8], p: &mut usize) -> Result<u32, String> {
            let end = p.checked_add(4).ok_or("frame")?;
            let v = b.get(*p..end).ok_or("frame")?;
            *p = end;
            Ok(u32::from_le_bytes([v[0], v[1], v[2], v[3]]))
        }
        let mut p = 0;
        let count = word(&out, &mut p)?;
        if count > 2 || word(&out, &mut p)? != 1 {
            return Err("row shape".into());
        }
        for _ in 0..count {
            let len = word(&out, &mut p)? as usize;
            let end = p.checked_add(len).ok_or("frame")?;
            if out.get(p..end).ok_or("frame")? != id {
                return Err("identity mismatch".into());
            }
            p = end;
        }
        if p != out.len() {
            return Err("frame tail".into());
        }
        match count {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err("multiple models for key".into()),
        }
    }
}

pub struct TypedMysqlTransaction {
    database: TypedMysql,
    connection: Connection,
    poisoned: bool,
    finished: bool,
    _thread: std::marker::PhantomData<*mut ()>,
}
impl TypedMysqlTransaction {
    fn usable(&self) -> Result<(), String> {
        if self.poisoned || self.finished {
            Err("unusable transaction".into())
        } else {
            Ok(())
        }
    }
    fn active(&mut self) -> Result<(), String> {
        if tx_boundary::mn_tx_active(self.connection.id) == 1 {
            Ok(())
        } else {
            Err("active transaction required".into())
        }
    }
    pub fn insert_with_key<M: Entity>(
        &mut self,
        change: Insert<M>,
        key: Column<M, Id>,
    ) -> Result<M, String> {
        self.usable()?;
        self.poisoned = true;
        self.active()?;
        let result = self
            .database
            .insert_with_key_inner(change, key, Some(&mut self.connection));
        if result.is_ok() {
            self.active()?;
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
        self.active()?;
        let result = self
            .database
            .update_with_key_inner(change, key, Some(&mut self.connection));
        if result.is_ok() {
            self.active()?;
            self.poisoned = false;
        }
        result
    }
    pub fn find<M: Entity>(
        &mut self,
        table: Table<M>,
        key: Column<M, Id>,
        value: &Id,
    ) -> Result<Option<M>, String> {
        self.usable()?;
        self.poisoned = true;
        self.active()?;
        let result = self
            .database
            .find_inner(table, key, value, Some(&mut self.connection));
        if result.is_ok() {
            self.active()?;
            self.poisoned = false;
        }
        result
    }
    pub fn commit(mut self) -> Result<(), String> {
        self.usable()?;
        self.poisoned = true;
        self.active()?;
        self.connection.ctl(1)?;
        self.finished = true;
        Ok(())
    }
    pub fn rollback(mut self) -> Result<(), String> {
        if self.finished {
            return Err("finished transaction".into());
        }
        match tx_boundary::mn_tx_active(self.connection.id) {
            1 => self.connection.ctl(2)?,
            0 => {}
            _ => return Err("transaction state unknown".into()),
        };
        self.finished = true;
        Ok(())
    }
}
impl Drop for TypedMysqlTransaction {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.connection.ctl(2);
            self.finished = true;
        }
    }
}
