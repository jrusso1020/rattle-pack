use super::boundary::*;
use crate::pack_db::RawRows;
impl Connection {
    pub(crate) fn query(
        &mut self,
        sql: &str,
        params: &[Option<&[u8]>],
        max: usize,
    ) -> Result<RawRows, String> {
        self.query_mode(sql, params, max, false, None)
    }
    pub(crate) fn guarded_query(
        &mut self,
        sql: &str,
        params: &[Option<&[u8]>],
        max: usize,
    ) -> Result<RawRows, String> {
        self.query_mode(sql, params, max, true, None)
    }
    fn query_mode(
        &mut self,
        sql: &str,
        params: &[Option<&[u8]>],
        max: usize,
        scoped: bool,
        typed: Option<(
            &[crate::pack_db::TransportValue],
            &[crate::pack_db::TransportKind],
        )>,
    ) -> Result<RawRows, String> {
        let statement = self
            .prepare_mode(sql.as_bytes(), scoped)
            .ok_or("native prepare")?;
        let mut columns = 0;
        let mut parameters = 0;
        if ps_shape(statement.id, &mut columns, &mut parameters) != 0 || parameters != params.len()
        {
            return Err("native shape".into());
        }
        if let Some((values, formats)) = typed {
            if values.len() != params.len() || formats.len() != columns {
                return Err("typed shape".into());
            }
            for (value, legacy) in values.iter().zip(params) {
                let matches = match value {
                    crate::pack_db::TransportValue::Text(raw) => raw.as_deref() == *legacy,
                    crate::pack_db::TransportValue::Binary(None) => legacy.is_none(),
                    crate::pack_db::TransportValue::Binary(Some(raw)) => {
                        if raw.len() > 4095 {
                            return Err("binary limit".into());
                        }
                        let binary =
                            crate::pack_db::Binary::new(raw).map_err(|_| "binary limit")?;
                        let encoded = crate::pack_db::BindValue::to_bind_bytes(&binary);
                        Some(encoded.as_slice()) == *legacy
                    }
                };
                if !matches {
                    return Err("typed binding mismatch".into());
                }
            }
        }
        for (i, value) in params.iter().enumerate() {
            let index = i32::try_from(i + 1).map_err(|_| "parameter index")?;
            let rc = if let Some((values, _)) = typed {
                match &values[i] {
                    crate::pack_db::TransportValue::Binary(Some(raw)) => {
                        ps_bind_blob(statement.id, index, raw, 0)
                    }
                    crate::pack_db::TransportValue::Binary(None) => {
                        ps_bind_blob(statement.id, index, &[], 1)
                    }
                    _ => match value {
                        Some(bytes) => ps_bind(statement.id, index, bytes, 0),
                        None => ps_bind(statement.id, index, &[], 1),
                    },
                }
            } else {
                match value {
                    Some(bytes) => ps_bind(statement.id, index, bytes, 0),
                    None => ps_bind(statement.id, index, &[], 1),
                }
            };
            if rc != 0 {
                return Err("native bind".into());
            }
        }
        let mut rows = Vec::new();
        let mut size = 0usize;
        loop {
            let status = ps_step(statement.id);
            if status == 3 {
                return Ok(rows);
            }
            if status != 2 {
                return Err("native step".into());
            }
            if rows.len() >= max {
                return Err("row cap".into());
            }
            let mut row = Vec::new();
            for column in 0..columns {
                let mut copied = 0;
                let binary = typed.is_some_and(|(_, formats)| {
                    formats[column] == crate::pack_db::TransportKind::Binary
                });
                let remaining = 1048576usize.checked_sub(size).ok_or("byte cap")?;
                let capacity = if binary {
                    remaining.saturating_sub(2) / 2
                } else {
                    remaining
                };
                let capacity = capacity.min(if binary { 4095 } else { 8192 });
                let mut bytes = vec![0u8; capacity];
                let status = if binary {
                    ps_copy_blob(
                        statement.id,
                        i32::try_from(column).map_err(|_| "column")?,
                        &mut bytes,
                        &mut copied,
                    )
                } else {
                    ps_copy(
                        statement.id,
                        i32::try_from(column).map_err(|_| "column")?,
                        &mut bytes,
                        &mut copied,
                    )
                };
                if status == 4 {
                    row.push(None);
                } else if status == 0 {
                    bytes.truncate(copied);
                    if binary {
                        if remaining < 2 {
                            return Err("byte cap".into());
                        }
                        let value =
                            crate::pack_db::Binary::new(&bytes).map_err(|_| "binary limit")?;
                        bytes = crate::pack_db::BindValue::to_bind_bytes(&value);
                    }
                    size = size.checked_add(bytes.len()).ok_or("byte overflow")?;
                    if size > 1048576 {
                        return Err("byte cap".into());
                    }
                    row.push(Some(bytes));
                } else {
                    return Err("native copy".into());
                }
            }
            rows.push(row);
        }
    }
    pub(crate) fn execute(&mut self, sql: &str) -> Result<(), String> {
        self.query(sql, &[], 0).map(|_| ())
    }
    pub(crate) fn script(&mut self, sql: &str) -> Result<(), String> {
        if ps_script(self.id, sql.as_bytes()) == 0 {
            Ok(())
        } else {
            Err("native script".into())
        }
    }
}

impl Connection {
    pub(crate) fn in_transaction(&self) -> bool {
        ps_in_transaction(self.id) == 1
    }
    pub(crate) fn transaction_check(&self, poisoned: &std::cell::Cell<bool>) -> Result<(), String> {
        if poisoned.get() || !self.in_transaction() {
            poisoned.set(true);
            Err(String::from("transaction is no longer usable"))
        } else {
            Ok(())
        }
    }
    pub(crate) fn transaction_operation<T>(
        &mut self,
        poisoned: &std::cell::Cell<bool>,
        operation: impl FnOnce(&mut Self) -> Result<T, String>,
    ) -> Result<T, String> {
        self.transaction_check(poisoned)?;
        let result = operation(self);
        if matches!(&result,Err(error) if matches!(error.as_str(),"row cap"|"byte cap"|"byte overflow"|"native copy"|"binary limit"))
        {
            poisoned.set(true);
        }
        if !self.in_transaction() {
            poisoned.set(true);
            return match result {
                Err(error) => Err(error),
                Ok(_) => Err(String::from("transaction ended during operation")),
            };
        }
        result
    }
}

impl Connection {
    pub(crate) fn query_typed(
        &mut self,
        sql: &str,
        params: &[Option<&[u8]>],
        values: &[crate::pack_db::TransportValue],
        formats: &[crate::pack_db::TransportKind],
        max: usize,
        scoped: bool,
    ) -> Result<RawRows, String> {
        self.query_mode(sql, params, max, scoped, Some((values, formats)))
    }
}
