//! Experimental Connector/C client and constrained pack_db adapter; no native proof.
use std::{
    ffi::{c_int, c_uint, c_ulong, c_void},
    marker::PhantomData,
    ptr::NonNull,
    rc::Rc,
};
unsafe extern "C" {
    fn pm_rows_open(p: *mut c_void) -> *mut c_void;
    fn pm_rows_close(p: *mut c_void);
    fn pm_columns(p: *mut c_void) -> c_uint;
    fn pm_next(p: *mut c_void) -> c_int;
    fn pm_length(p: *mut c_void, i: c_uint) -> c_ulong;
    fn pm_null(p: *mut c_void, i: c_uint) -> c_int;
    fn pm_copy_column(p: *mut c_void, i: c_uint, out: *mut u8, length: c_ulong) -> c_int;
    fn pm_control(p: *mut c_void, action: c_int) -> c_int;
    fn pm_open(port: c_uint) -> *mut c_void;
    fn pm_close(p: *mut c_void);
    fn pm_tx_active(p: *mut c_void) -> c_int;
    #[cfg(feature = "savepoints")]
    fn pm_savepoint(p: *mut c_void, op: c_uint, mark: u64) -> c_int;
    fn pm_prepare(p: *mut c_void, s: *const u8, n: c_ulong) -> *mut c_void;
    fn pm_finalize(p: *mut c_void);
    fn pm_params(p: *mut c_void) -> c_uint;
    fn pm_bind(p: *mut c_void, i: c_uint, v: *const u8, n: c_ulong, null: c_int) -> c_int;
    fn pm_execute(p: *mut c_void) -> c_int;
    fn pm_insert_id(p: *mut c_void) -> u64;
    fn pm_affected_rows(p: *mut c_void) -> u64;
    fn pm_scalar(
        p: *mut c_void,
        out: *mut u8,
        cap: c_ulong,
        n: *mut c_ulong,
        null: *mut c_int,
    ) -> c_int;
}
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Configuration,
    Connect,
    Statement,
    Bindings,
    Execute,
    Result,
    Unusable,
    Unsupported,
}
pub struct Connection {
    raw: NonNull<c_void>,
    _local: PhantomData<Rc<()>>,
}
impl Drop for Connection {
    fn drop(&mut self) {
        unsafe { pm_close(self.raw.as_ptr()) }
    }
}
struct Statement(NonNull<c_void>);
impl Drop for Statement {
    fn drop(&mut self) {
        unsafe { pm_finalize(self.0.as_ptr()) }
    }
}
impl Connection {
    pub fn open(port: u16) -> Result<Self, Error> {
        if port == 0 {
            return Err(Error::Configuration);
        }
        let raw = NonNull::new(unsafe { pm_open(port.into()) }).ok_or(Error::Connect)?;
        Ok(Self {
            raw,
            _local: PhantomData,
        })
    }
    // Parameters borrow caller bytes until synchronous execution/result copy completes.
    fn run(
        &mut self,
        sql: &str,
        params: &[Option<&[u8]>],
        scalar: u8,
    ) -> Result<Option<Vec<u8>>, Error> {
        if sql.len() > 65536
            || params.len() > 64
            || params.iter().flatten().any(|v| v.len() > 1048576)
        {
            return Err(Error::Bindings);
        }
        let s = Statement(
            NonNull::new(unsafe {
                pm_prepare(self.raw.as_ptr(), sql.as_ptr(), sql.len() as c_ulong)
            })
            .ok_or(Error::Statement)?,
        );
        unsafe {
            if pm_params(s.0.as_ptr()) as usize != params.len() {
                return Err(Error::Bindings);
            }
            for (i, v) in params.iter().enumerate() {
                let bytes = v.unwrap_or(&[]);
                if pm_bind(
                    s.0.as_ptr(),
                    i as c_uint,
                    bytes.as_ptr(),
                    bytes.len() as c_ulong,
                    v.is_none() as c_int,
                ) != 0
                {
                    return Err(Error::Bindings);
                }
            }
            if pm_execute(s.0.as_ptr()) != 0 {
                return Err(Error::Execute);
            }
            if scalar == 3 {
                let count = pm_affected_rows(s.0.as_ptr());
                if count > 16 {
                    return Err(Error::Result);
                }
                return Ok(Some(count.to_le_bytes().to_vec()));
            }
            if scalar == 2 {
                let key = pm_insert_id(s.0.as_ptr());
                if pm_affected_rows(s.0.as_ptr()) != 1 || key == 0 || key > i64::MAX as u64 {
                    return Err(Error::Result);
                }
                return Ok(Some(key.to_string().into_bytes()));
            }
            if scalar == 0 {
                return Ok(None);
            }
            let mut out = vec![0u8; 1048576];
            let mut n = 0;
            let mut null = 0;
            if pm_scalar(
                s.0.as_ptr(),
                out.as_mut_ptr(),
                out.len() as c_ulong,
                &mut n,
                &mut null,
            ) != 0
            {
                return Err(Error::Result);
            }
            if null != 0 {
                Ok(None)
            } else {
                out.truncate(n as usize);
                Ok(Some(out))
            }
        }
    }
    pub(crate) fn execute_count(
        &mut self,
        sql: &str,
        params: &[Option<&[u8]>],
    ) -> Result<u64, Error> {
        let bytes = self.run(sql, params, 3)?.ok_or(Error::Result)?;
        Ok(u64::from_le_bytes(
            bytes.try_into().map_err(|_| Error::Result)?,
        ))
    }
    pub(crate) fn execute_generated(
        &mut self,
        sql: &str,
        params: &[Option<&[u8]>],
    ) -> Result<Vec<u8>, Error> {
        self.run(sql, params, 2)?.ok_or(Error::Result)
    }
    /// Trusted administrative SQL only; no SQL concatenation with request values.
    pub fn execute(&mut self, sql: &str, params: &[Option<&[u8]>]) -> Result<(), Error> {
        self.run(sql, params, 0).map(|_| ())
    }
    pub fn scalar(
        &mut self,
        sql: &str,
        params: &[Option<&[u8]>],
    ) -> Result<Option<Vec<u8>>, Error> {
        self.run(sql, params, 1)
    }
    fn control(&mut self, action: c_int) -> Result<(), Error> {
        if unsafe { pm_control(self.raw.as_ptr(), action) } == 0 {
            Ok(())
        } else {
            Err(Error::Execute)
        }
    }
    #[cfg(feature = "savepoints")]
    fn savepoint_control(&mut self, op: u32, mark: u64) -> Result<(), Error> {
        if unsafe { pm_savepoint(self.raw.as_ptr(), op, mark) } == 0 {
            Ok(())
        } else {
            Err(Error::Unusable)
        }
    }
    fn tx_active(&mut self) -> Result<bool, Error> {
        match unsafe { pm_tx_active(self.raw.as_ptr()) } {
            1 => Ok(true),
            0 => Ok(false),
            _ => Err(Error::Unusable),
        }
    }
    pub fn begin(&mut self) -> Result<Transaction<'_>, Error> {
        self.control(0)?;
        Ok(Transaction {
            connection: self,
            finished: false,
            poisoned: false,
        })
    }
}
pub struct Transaction<'a> {
    connection: &'a mut Connection,
    finished: bool,
    poisoned: bool,
}
impl Transaction<'_> {
    pub fn execute(&mut self, sql: &str, params: &[Option<&[u8]>]) -> Result<(), Error> {
        if self.poisoned {
            return Err(Error::Unusable);
        }
        // This first slice admits only DML, never DDL/CALL/transaction control.
        let keyword = sql.split_whitespace().next().unwrap_or("");
        if !["INSERT", "UPDATE", "DELETE"]
            .iter()
            .any(|v| keyword.eq_ignore_ascii_case(v))
        {
            self.poisoned = true;
            return Err(Error::Statement);
        }
        let r = self.connection.execute(sql, params);
        if r.is_err() {
            self.poisoned = true
        }
        r
    }
    pub fn commit(mut self) -> Result<(), Error> {
        if self.poisoned {
            return Err(Error::Unusable);
        }
        self.connection.control(1)?;
        self.finished = true;
        Ok(())
    }
    pub fn rollback(mut self) -> Result<(), Error> {
        self.connection.control(2)?;
        self.finished = true;
        Ok(())
    }
}
impl Drop for Transaction<'_> {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.connection.control(2);
        }
    }
}

struct Rows(NonNull<c_void>);
impl Drop for Rows {
    fn drop(&mut self) {
        unsafe { pm_rows_close(self.0.as_ptr()) }
    }
}
impl Connection {
    pub fn rows(
        &mut self,
        sql: &str,
        params: &[Option<&[u8]>],
        max: usize,
    ) -> Result<pack_db::RawRows, Error> {
        if sql.len() > 65536
            || params.len() > 64
            || max > 64
            || params.iter().flatten().any(|v| v.len() > 1048576)
        {
            return Err(Error::Bindings);
        }
        let statement = Statement(
            NonNull::new(unsafe {
                pm_prepare(self.raw.as_ptr(), sql.as_ptr(), sql.len() as c_ulong)
            })
            .ok_or(Error::Statement)?,
        );
        unsafe {
            let p = statement.0.as_ptr();
            if pm_params(p) as usize != params.len() {
                return Err(Error::Bindings);
            }
            for (i, v) in params.iter().enumerate() {
                let bytes = v.unwrap_or(&[]);
                if pm_bind(
                    p,
                    i as c_uint,
                    bytes.as_ptr(),
                    bytes.len() as c_ulong,
                    v.is_none() as c_int,
                ) != 0
                {
                    return Err(Error::Bindings);
                }
            }
            if pm_execute(p) != 0 {
                return Err(Error::Execute);
            }
            let rows = Rows(NonNull::new(pm_rows_open(p)).ok_or(Error::Result)?);
            let mut output = Vec::new();
            let mut total = 0usize;
            loop {
                match pm_next(rows.0.as_ptr()) {
                    0 => break,
                    1 => {
                        if output.len() >= max {
                            return Err(Error::Result);
                        }
                        let mut row = Vec::new();
                        for i in 0..pm_columns(rows.0.as_ptr()) {
                            if pm_null(rows.0.as_ptr(), i) != 0 {
                                row.push(None);
                                continue;
                            }
                            let n = pm_length(rows.0.as_ptr(), i) as usize;
                            total = total.checked_add(n).ok_or(Error::Result)?;
                            if total > 1048576 {
                                return Err(Error::Result);
                            }
                            let mut bytes = vec![0u8; n];
                            if pm_copy_column(rows.0.as_ptr(), i, bytes.as_mut_ptr(), n as c_ulong)
                                != 0
                            {
                                return Err(Error::Result);
                            }
                            row.push(Some(bytes));
                        }
                        output.push(row);
                    }
                    _ => return Err(Error::Result),
                }
            }
            Ok(output)
        }
    }
}
mod adapter;
mod plan;
pub use adapter::{Mysql, MysqlSession};

pub mod raw_blob;
mod typed;
pub use typed::{TypedMysql, TypedMysqlTransaction};
