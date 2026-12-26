use super::boundary::*;
use crate::pack_db::RawRows;
impl Connection {
    pub(crate) fn query(
        &mut self,
        sql: &str,
        params: &[Option<&[u8]>],
        max: usize,
    ) -> Result<RawRows, String> {
        self.query_mode(sql, params, max, false)
    }
    pub(crate) fn guarded_query(
        &mut self,
        sql: &str,
        params: &[Option<&[u8]>],
        max: usize,
    ) -> Result<RawRows, String> {
        self.query_mode(sql, params, max, true)
    }
    fn query_mode(
        &mut self,
        sql: &str,
        params: &[Option<&[u8]>],
        max: usize,
        scoped: bool,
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
        for (i, value) in params.iter().enumerate() {
            let index = i32::try_from(i + 1).map_err(|_| "parameter index")?;
            let rc = match value {
                Some(bytes) => ps_bind(statement.id, index, bytes, 0),
                None => ps_bind(statement.id, index, &[], 1),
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
                let mut bytes = vec![0u8; 8192];
                let mut copied = 0;
                let status = ps_copy(
                    statement.id,
                    i32::try_from(column).map_err(|_| "column")?,
                    &mut bytes,
                    &mut copied,
                );
                if status == 4 {
                    row.push(None);
                } else if status == 0 {
                    size = size.checked_add(copied).ok_or("byte overflow")?;
                    if size > 1048576 {
                        return Err("byte cap".into());
                    }
                    bytes.truncate(copied);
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
        if matches!(&result,Err(error) if matches!(error.as_str(),"row cap"|"byte cap"|"byte overflow"|"native copy"))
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
