//! Experimental Linux/macOS SQLite FFI and existing pack_db trait adapter.
//! No native Rattle proof support is claimed. Connections are neither Send nor
//! Sync: their private raw pointer cannot be shared across Rust threads.
use pack_db::*;
use std::{
    cell::Cell,
    ffi::{c_char, c_int, c_void, CStr, CString},
    ptr,
};
#[link(name = "c")]
unsafe extern "C" {
    fn sqlite3_set_authorizer(
        db: *mut c_void,
        callback: Option<
            unsafe extern "C" fn(
                *mut c_void,
                c_int,
                *const c_char,
                *const c_char,
                *const c_char,
                *const c_char,
            ) -> c_int,
        >,
        data: *mut c_void,
    ) -> c_int;
    fn sqlite3_libversion_number() -> c_int;
    fn sqlite3_open(n: *const c_char, p: *mut *mut c_void) -> c_int;
    fn sqlite3_get_autocommit(p: *mut c_void) -> c_int;
    fn sqlite3_close(p: *mut c_void) -> c_int;
    fn sqlite3_prepare_v2(
        p: *mut c_void,
        s: *const c_char,
        n: c_int,
        t: *mut *mut c_void,
        tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_bind_blob(
        t: *mut c_void,
        i: c_int,
        v: *const c_void,
        n: c_int,
        d: Option<unsafe extern "C" fn(*mut c_void)>,
    ) -> c_int;
    fn sqlite3_column_blob(t: *mut c_void, i: c_int) -> *const u8;
    fn sqlite3_bind_text(
        t: *mut c_void,
        i: c_int,
        v: *const c_char,
        n: c_int,
        d: Option<unsafe extern "C" fn(*mut c_void)>,
    ) -> c_int;
    fn sqlite3_bind_null(t: *mut c_void, i: c_int) -> c_int;
    fn sqlite3_step(t: *mut c_void) -> c_int;
    fn sqlite3_changes64(db: *mut c_void) -> i64;
    fn sqlite3_stmt_readonly(t: *mut c_void) -> c_int;
    fn sqlite3_bind_parameter_count(t: *mut c_void) -> c_int;
    fn sqlite3_bind_parameter_name(t: *mut c_void, i: c_int) -> *const c_char;
    fn sqlite3_finalize(t: *mut c_void) -> c_int;
    fn sqlite3_column_count(t: *mut c_void) -> c_int;
    fn sqlite3_column_type(t: *mut c_void, i: c_int) -> c_int;
    fn sqlite3_column_text(t: *mut c_void, i: c_int) -> *const u8;
    fn sqlite3_column_bytes(t: *mut c_void, i: c_int) -> c_int;

}
pub struct Connection(*mut c_void);
impl Drop for Connection {
    fn drop(&mut self) {
        unsafe {
            sqlite3_close(self.0);
        }
    }
}
impl Connection {
    pub fn query(
        &self,
        sql: &str,
        params: &[Option<&[u8]>],
        max: usize,
    ) -> Result<RawRows, String> {
        self.query_transport(sql, params, max, &[], &[])
    }
    pub fn typed_query(
        &self,
        sql: &str,
        params: &[TransportValue],
        formats: &[TransportKind],
        max: usize,
    ) -> Result<RawRows, String> {
        if params
            .iter()
            .any(|v| matches!(v,TransportValue::Binary(Some(raw)) if raw.len()>4095))
        {
            return Err("Binary input bound".into());
        }
        let bytes = params
            .iter()
            .map(|v| match v {
                TransportValue::Text(v) | TransportValue::Binary(v) => v.as_deref(),
            })
            .collect::<Vec<_>>();
        let kinds = params.iter().map(TransportValue::kind).collect::<Vec<_>>();
        self.query_transport(sql, &bytes, max, &kinds, formats)
    }
    fn query_transport(
        &self,
        sql: &str,
        params: &[Option<&[u8]>],
        max: usize,
        kinds: &[TransportKind],
        formats: &[TransportKind],
    ) -> Result<RawRows, String> {
        self.query_transport_count(sql, params, max, kinds, formats, None)
    }
    fn insert_count(&self, sql: &str, params: &[Option<&[u8]>]) -> Result<u64, String> {
        let mut count = 0;
        self.query_transport_count(sql, params, 0, &[], &[], Some(&mut count))?;
        Ok(count)
    }
    fn query_transport_count(
        &self,
        sql: &str,
        params: &[Option<&[u8]>],
        max: usize,
        kinds: &[TransportKind],
        formats: &[TransportKind],
        mut count: Option<&mut u64>,
    ) -> Result<RawRows, String> {
        // SAFETY: self owns a live connection; the prepared statement guard
        // finalizes before SQL/parameter borrows end. SQLITE_STATIC bindings
        // borrow caller bytes only for this synchronous call. Column bytes are
        // copied before another step/finalization and NULL/OOM are checked.
        unsafe {
            if sql.len() > 1048576
                || params.len() > 32766
                || params.iter().flatten().any(|b| b.len() > 8192)
            {
                return Err("input limit".into());
            }
            let s = CString::new(sql).map_err(|_| "SQL contains NUL")?;
            let mut t = ptr::null_mut();
            if params.iter().enumerate().any(|(i, b)| {
                kinds.get(i) != Some(&TransportKind::Binary)
                    && b.is_some_and(|b| std::str::from_utf8(b).is_err())
            }) {
                return Err("invalid UTF-8 binding".into());
            }
            let mut tail = ptr::null();
            let err = || String::from("SQLite operation rejected");
            if sqlite3_prepare_v2(self.0, s.as_ptr(), -1, &mut t, &mut tail) != 0 {
                return Err(err());
            }
            let _statement = Statement(t);
            if t.is_null() {
                return Err("empty SQL".into());
            }
            if count.is_some() && (sqlite3_stmt_readonly(t) != 0 || sqlite3_column_count(t) != 0) {
                return Err("non-insert count statement".into());
            }

            if !CStr::from_ptr(tail)
                .to_bytes()
                .iter()
                .all(u8::is_ascii_whitespace)
            {
                return Err("expected one statement".into());
            }
            if sqlite3_bind_parameter_count(t) as usize != params.len() {
                return Err("parameter count".into());
            }
            let mut slots = Vec::new();
            for i in 1..=params.len() {
                let name = sqlite3_bind_parameter_name(t, i as _);
                let index = if name.is_null() {
                    i
                } else {
                    let name = CStr::from_ptr(name).to_bytes();
                    if !matches!(name.first(), Some(b'?' | b'$')) {
                        return Err("unsupported parameter name".into());
                    }
                    std::str::from_utf8(&name[1..])
                        .map_err(|_| "parameter name")?
                        .parse::<usize>()
                        .map_err(|_| "parameter index")?
                };
                if index == 0 || index > params.len() {
                    return Err("parameter range".into());
                }
                slots.push(index - 1);
            }
            if !formats.is_empty() && formats.len() != sqlite3_column_count(t) as usize {
                return Err("result format width".into());
            }
            let result = (|| {
                for (i, slot) in slots.iter().enumerate() {
                    let v = &params[*slot];
                    let rc = match v {
                        Some(b) if kinds.get(*slot) == Some(&TransportKind::Binary) => {
                            sqlite3_bind_blob(t, (i + 1) as _, b.as_ptr() as _, b.len() as _, None)
                        }
                        Some(b) => {
                            sqlite3_bind_text(t, (i + 1) as _, b.as_ptr() as _, b.len() as _, None)
                        }
                        None => sqlite3_bind_null(t, (i + 1) as _),
                    };
                    if rc != 0 {
                        return Err(err());
                    }
                }
                let mut rows = vec![];
                let mut bytes = 0usize;
                loop {
                    match sqlite3_step(t) {
                        100 => {
                            if rows.len() >= max {
                                return Err("row cap".into());
                            }
                            let mut row = vec![];
                            for i in 0..sqlite3_column_count(t) {
                                row.push(if sqlite3_column_type(t, i) == 5 {
                                    None
                                } else {
                                    let binary =
                                        formats.get(i as usize) == Some(&TransportKind::Binary);
                                    if binary && sqlite3_column_type(t, i) != 4 {
                                        return Err("expected SQLite BLOB storage".into());
                                    }
                                    let b = if binary {
                                        sqlite3_column_blob(t, i)
                                    } else {
                                        sqlite3_column_text(t, i)
                                    };
                                    let length = sqlite3_column_bytes(t, i) as usize;
                                    bytes = bytes
                                        .checked_add(if binary {
                                            if length > 4095 {
                                                return Err("BLOB exceeds Binary bound".into());
                                            }
                                            length
                                                .checked_mul(2)
                                                .and_then(|n| n.checked_add(2))
                                                .ok_or("result size overflow")?
                                        } else {
                                            length
                                        })
                                        .ok_or("result size overflow")?;
                                    if bytes > 1048576 {
                                        return Err("result byte cap".into());
                                    }
                                    if b.is_null() && (!binary || length != 0) {
                                        return Err("SQLite conversion allocation failed".into());
                                    }
                                    let raw = if length == 0 {
                                        Vec::new()
                                    } else {
                                        std::slice::from_raw_parts(b, length).to_vec()
                                    };
                                    Some(if binary {
                                        Binary::new(&raw)
                                            .map_err(|_| "BLOB exceeds Binary bound")?
                                            .to_bind_bytes()
                                    } else {
                                        raw
                                    })
                                });
                            }
                            rows.push(row)
                        }
                        101 => {
                            if let Some(out) = count.as_deref_mut() {
                                let actual = u64::try_from(sqlite3_changes64(self.0))
                                    .map_err(|_| "negative changes")?;
                                if actual > 16 {
                                    return Err("insert count bound".into());
                                }
                                *out = actual;
                            }
                            return Ok(rows);
                        }
                        _ => return Err(err()),
                    }
                }
            })();
            result
        }
    }
    fn guarded_query(
        &self,
        sql: &str,
        params: &[Option<&[u8]>],
        max: usize,
    ) -> Result<RawRows, String> {
        if unsafe { sqlite3_set_authorizer(self.0, Some(migration_authorizer), ptr::null_mut()) }
            != 0
        {
            return Err(String::from("SQL authorizer unavailable"));
        }
        let _authorization = MigrationAuthorization(self.0);
        self.query(sql, params, max)
    }
    fn in_transaction(&self) -> bool {
        // SAFETY: this private pointer belongs to a live, exclusively scoped connection.
        unsafe { sqlite3_get_autocommit(self.0) == 0 }
    }
    fn transaction_check(&self, poisoned: &Cell<bool>) -> Result<(), String> {
        if poisoned.get() || !self.in_transaction() {
            poisoned.set(true);
            Err(String::from("transaction is no longer usable"))
        } else {
            Ok(())
        }
    }
    fn transaction_operation<T>(
        &self,
        poisoned: &Cell<bool>,
        operation: impl FnOnce(&Self) -> Result<T, String>,
    ) -> Result<T, String> {
        self.transaction_check(poisoned)?;
        let result = operation(self);
        // SQLite can apply every RETURNING write before result copying is complete.
        // Rejecting the result must also make the enclosing transaction abort.
        if matches!(&result, Err(error) if matches!(error.as_str(),
            "row cap" | "result byte cap" | "result size overflow" |
            "SQLite conversion allocation failed" | "expected SQLite BLOB storage" | "BLOB exceeds Binary bound" | "result format width"))
        {
            poisoned.set(true);
        }
        if !self.in_transaction() {
            poisoned.set(true);
            // Preserve the engine's original operation error when there is one.
            return match result {
                Err(error) => Err(error),
                Ok(_) => Err(String::from("transaction ended during operation")),
            };
        }
        result
    }
    pub fn execute(&self, s: &str) -> Result<(), String> {
        self.query(s, &[], 0).map(|_| ())
    }
}

// Private RAII owner; no statement pointer escapes to callers.
struct Statement(*mut c_void);
impl Drop for Statement {
    fn drop(&mut self) {
        unsafe {
            sqlite3_finalize(self.0);
        }
    }
}
impl Connection {
    pub fn open(path: &str) -> Result<Self, String> {
        if unsafe { sqlite3_libversion_number() } < 3_035_000 {
            return Err(String::from("SQLite 3.35 or newer is required"));
        }
        let path = CString::new(path).map_err(|_| "path contains NUL")?;
        let mut p = ptr::null_mut();
        let rc = unsafe { sqlite3_open(path.as_ptr(), &mut p) };
        if rc != 0 {
            if !p.is_null() {
                unsafe {
                    sqlite3_close(p);
                }
            }
            return Err(format!("SQLite open code {rc}"));
        }
        let c = Self(p);
        c.execute("PRAGMA foreign_keys=ON")?;
        if c.query("PRAGMA foreign_keys", &[], 1)? != vec![vec![Some(b"1".to_vec())]] {
            return Err("foreign keys unavailable".into());
        }
        Ok(c)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lifecycle_binding_and_fk() {
        let c = Connection::open(":memory:").unwrap();
        assert_eq!(
            c.query("SELECT ?2,?1,?2,NULL", &[Some(b"alpha"), Some(b"beta")], 1)
                .unwrap(),
            vec![vec![
                Some(b"beta".to_vec()),
                Some(b"alpha".to_vec()),
                Some(b"beta".to_vec()),
                None
            ]]
        );
        c.execute("CREATE TABLE parent(id INTEGER PRIMARY KEY)")
            .unwrap();
        c.execute("CREATE TABLE child(id INTEGER REFERENCES parent(id))")
            .unwrap();
        assert!(c.execute("INSERT INTO child VALUES(99)").is_err());
        assert!(c.query("SELECT 1 UNION ALL SELECT 2", &[], 1).is_err());
        assert_eq!(
            c.query("SELECT $2,$1,$2", &[Some(b"a"), Some(b"b")], 1)
                .unwrap()[0],
            vec![
                Some(b"b".to_vec()),
                Some(b"a".to_vec()),
                Some(b"b".to_vec())
            ]
        );
        assert!(c.query("SELECT ?1", &[], 1).is_err());
        assert!(c.execute("SELECT 1; SELECT 2").is_err());
        assert!(c.execute("").is_err());
        assert_eq!(
            c.query("SELECT 3", &[], 1).unwrap()[0][0],
            Some(b"3".to_vec())
        );
    }
}

/// An exclusive transaction borrow; dropping unfinished work rolls it back.
pub struct Transaction<'a> {
    connection: &'a mut Connection,
    finished: bool,
    poisoned: Cell<bool>,
}
impl Connection {
    pub fn begin(&mut self) -> Result<Transaction<'_>, String> {
        self.execute("BEGIN IMMEDIATE")?;
        Ok(Transaction {
            connection: self,
            finished: false,
            poisoned: Cell::new(false),
        })
    }
}
impl Transaction<'_> {
    pub fn query(
        &mut self,
        sql: &str,
        params: &[Option<&[u8]>],
        max: usize,
    ) -> Result<RawRows, String> {
        self.connection
            .transaction_operation(&self.poisoned, |connection| {
                connection.guarded_query(sql, params, max)
            })
    }
    pub fn commit(mut self) -> Result<(), String> {
        self.connection.transaction_check(&self.poisoned)?;
        self.connection.execute("COMMIT")?;
        self.finished = true;
        Ok(())
    }
    pub fn rollback(mut self) -> Result<(), String> {
        if self.connection.in_transaction() {
            self.connection.execute("ROLLBACK")?;
        }
        self.finished = true;
        Ok(())
    }
}
impl Drop for Transaction<'_> {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.connection.execute("ROLLBACK");
        }
    }
}

#[cfg(test)]
mod file_tests {
    use super::*;
    #[test]
    fn persistence_contention_and_drop_rollback() {
        let path = std::env::temp_dir().join(format!("pack-sqlite-{}.db", std::process::id()));
        let path = path.to_str().unwrap();
        let mut first = Connection::open(path).unwrap();
        first
            .execute("CREATE TABLE sample(id INTEGER PRIMARY KEY)")
            .unwrap();
        let mut second = Connection::open(path).unwrap();
        {
            let mut tx = first.begin().unwrap();
            tx.query("INSERT INTO sample VALUES(?1)", &[Some(b"1")], 0)
                .unwrap();
            assert!(second.begin().is_err());
        }
        assert!(second
            .query("SELECT id FROM sample", &[], 1)
            .unwrap()
            .is_empty());
        let mut tx = first.begin().unwrap();
        tx.query("INSERT INTO sample VALUES(?1)", &[Some(b"2")], 0)
            .unwrap();
        tx.commit().unwrap();
        drop(first);
        drop(second);
        let mut reopened = Connection::open(path).unwrap();
        assert_eq!(
            reopened.query("SELECT id FROM sample", &[], 1).unwrap()[0][0],
            Some(b"2".to_vec())
        );
        let mut aborted = reopened.begin().unwrap();
        assert!(aborted
            .query("INSERT OR ROLLBACK INTO sample VALUES(2)", &[], 0)
            .is_err());
        assert!(aborted
            .query("INSERT INTO sample VALUES(3)", &[], 0)
            .is_err());
        assert!(aborted.commit().is_err());
        assert_eq!(
            reopened.query("SELECT id FROM sample", &[], 1).unwrap(),
            vec![vec![Some(b"2".to_vec())]]
        );
        drop(reopened);
        std::fs::remove_file(path).unwrap();
    }
}

mod adapter;
pub use adapter::{Sqlite, SqliteSession, TypedSqlite, TypedSqliteTransaction};
mod schema;
pub use schema::SqliteSchema;
impl Connection {
    /// Execute trusted migration SQL, using SQLite's parser for statement boundaries.
    fn script(&self, sql: &str) -> Result<(), String> {
        // The callback borrows no Rust state, allocates nothing and cannot unwind.
        // Install before preparing ANY script statement; reset on every exit.
        if unsafe { sqlite3_set_authorizer(self.0, Some(migration_authorizer), ptr::null_mut()) }
            != 0
        {
            return Err("migration authorizer unavailable".into());
        }
        let _authorization = MigrationAuthorization(self.0);
        let sql = CString::new(sql).map_err(|_| "SQL contains NUL")?;
        let mut current = sql.as_ptr();
        unsafe {
            while *current != 0 {
                let mut statement = ptr::null_mut();
                let mut tail = ptr::null();
                if sqlite3_prepare_v2(self.0, current, -1, &mut statement, &mut tail) != 0 {
                    return Err("migration prepare rejected".into());
                }
                let _guard = Statement(statement);
                if tail <= current {
                    return Err("migration parser made no progress".into());
                }
                if !statement.is_null() {
                    loop {
                        match sqlite3_step(statement) {
                            101 => break,
                            100 => {}
                            _ => return Err("migration statement rejected".into()),
                        }
                    }
                }
                current = tail;
            }
        }
        Ok(())
    }
}

// SQLite authorizer action codes: PRAGMA, TRANSACTION, ATTACH, DETACH, SAVEPOINT.
// Deny connection/transaction escape, including SQL hidden behind comments/casing.
unsafe extern "C" fn migration_authorizer(
    _: *mut c_void,
    action: c_int,
    _: *const c_char,
    _: *const c_char,
    _: *const c_char,
    _: *const c_char,
) -> c_int {
    if matches!(action, 19 | 22 | 24 | 25 | 32) {
        1
    } else {
        0
    }
}
struct MigrationAuthorization(*mut c_void);
impl Drop for MigrationAuthorization {
    fn drop(&mut self) {
        unsafe {
            sqlite3_set_authorizer(self.0, None, ptr::null_mut());
        }
    }
}

#[cfg(test)]
#[test]
fn empty_count_sql_is_rejected_before_statement_inspection() {
    let c = Connection::open(":memory:").unwrap();
    assert!(c.insert_count("", &[]).is_err());
}
