//! Explicit raw driver experiment; no model Binary capability or hex convention.
use super::*;
#[derive(Clone, Debug)]
pub enum RawParam {
    Text(Option<Vec<u8>>),
    Blob(Option<Vec<u8>>),
}
unsafe extern "C" {
    fn pm_bind_blob(p: *mut c_void, i: c_uint, v: *const u8, n: c_ulong, null: c_int) -> c_int;
    fn pm_blob_scalar(
        p: *mut c_void,
        out: *mut u8,
        cap: c_ulong,
        n: *mut c_ulong,
        null: *mut c_int,
    ) -> c_int;
}
impl Connection {
    pub fn execute_raw(&mut self, sql: &str, params: &[RawParam]) -> Result<(), Error> {
        self.raw_blob_run(sql, params, false).map(|_| ())
    }
    pub fn blob_scalar(
        &mut self,
        sql: &str,
        params: &[RawParam],
    ) -> Result<Option<Vec<u8>>, Error> {
        self.raw_blob_run(sql, params, true)
    }
    fn raw_blob_run(
        &mut self,
        sql: &str,
        params: &[RawParam],
        result: bool,
    ) -> Result<Option<Vec<u8>>, Error> {
        if sql.len() > 65536 || params.len() > 64 {
            return Err(Error::Bindings);
        }
        for p in params {
            match p {
                RawParam::Blob(Some(b)) if b.len() > 4095 => return Err(Error::Bindings),
                RawParam::Text(Some(b)) if b.len() > 1048576 => return Err(Error::Bindings),
                _ => {}
            }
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
            for (i, p) in params.iter().enumerate() {
                let (v, blob) = match p {
                    RawParam::Text(v) => (v, false),
                    RawParam::Blob(v) => (v, true),
                };
                let b = v.as_deref().unwrap_or(&[]);
                let rc = if blob {
                    pm_bind_blob(
                        s.0.as_ptr(),
                        i as c_uint,
                        b.as_ptr(),
                        b.len() as c_ulong,
                        v.is_none() as c_int,
                    )
                } else {
                    pm_bind(
                        s.0.as_ptr(),
                        i as c_uint,
                        b.as_ptr(),
                        b.len() as c_ulong,
                        v.is_none() as c_int,
                    )
                };
                if rc != 0 {
                    return Err(Error::Bindings);
                }
            }
            if pm_execute(s.0.as_ptr()) != 0 {
                return Err(Error::Execute);
            }
            if !result {
                return Ok(None);
            }
            let mut b = vec![0; 4095];
            let mut n = 0;
            let mut null = 0;
            if pm_blob_scalar(s.0.as_ptr(), b.as_mut_ptr(), 4095, &mut n, &mut null) != 0
                || n > 4095
            {
                return Err(Error::Result);
            }
            if null != 0 {
                Ok(None)
            } else {
                b.truncate(n as usize);
                Ok(Some(b))
            }
        }
    }
}
impl Transaction<'_> {
    pub fn execute_raw(&mut self, sql: &str, params: &[RawParam]) -> Result<(), Error> {
        if self.poisoned {
            return Err(Error::Unusable);
        }
        if !["INSERT", "UPDATE", "DELETE"].iter().any(|k| {
            sql.split_whitespace()
                .next()
                .unwrap_or("")
                .eq_ignore_ascii_case(k)
        }) {
            self.poisoned = true;
            return Err(Error::Statement);
        }
        let result = self.connection.execute_raw(sql, params);
        if result.is_err() {
            self.poisoned = true;
        }
        result
    }
}
