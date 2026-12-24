//! One concurrent index command per checkout, outside a transaction block.
use super::{exchange, io_timeout, prepare, Cycle, Error, LocalRepo, QueryKind, Reply, AUTOCOMMIT};
use std::time::Duration;

impl LocalRepo<'_> {
    /// Run one trusted renderer's concurrent index command. The pair of integer
    /// parameters identifies the session advisory lock shared with migrations.
    /// Prefix checks are for mistakes only. Never pass request data as SQL.
    pub fn concurrent_index(
        &self,
        sql: &str,
        lock: [&[u8]; 2],
        timeout: Duration,
    ) -> Result<(), Error> {
        let ms = timeout.as_millis();
        if !(1..=i32::MAX as u128).contains(&ms)
            || Duration::from_millis(ms as u64) != timeout
            || sql.contains(';')
        {
            return Err(Error::InvalidInput);
        }
        let tag: &[u8] = if sql.starts_with("CREATE INDEX CONCURRENTLY ")
            || sql.starts_with("CREATE UNIQUE INDEX CONCURRENTLY ")
        {
            b"CREATE INDEX\0"
        } else if sql.starts_with("DROP INDEX CONCURRENTLY ") {
            b"DROP INDEX\0"
        } else {
            return Err(Error::InvalidInput);
        };
        let request = prepare(sql, &[])?;
        let path = prepare("SET search_path = pg_catalog", &[])?;
        let budget = prepare(&format!("SET statement_timeout = {ms}"), &[])?;
        let acquire = prepare(
            "SELECT pg_catalog.pg_advisory_lock($1::integer, $2::integer)",
            &lock,
        )?;
        let timer = self.trace.start(QueryKind::Statement);
        let result = self.connect().and_then(|mut conn| {
            // Both the lock wait and DDL have a server-side budget. Allow a
            // margin for PostgreSQL to report cancellation before the socket expires.
            conn.socket
                .stream
                .set_read_timeout(Some(timeout + io_timeout()))
                .map_err(|_| Error::Unavailable)?;
            let set = Cycle {
                command: Some(b"SET\0"),
                ..AUTOCOMMIT
            };
            for setting in [&path, &budget] {
                exchange(&mut conn.socket.stream, setting, set, 0)?;
            }
            let locked = conn.operation(|stream| exchange(stream, &acquire, AUTOCOMMIT, 1))?;
            if locked.tag != b"SELECT 1\0" || locked.rows.len() != 1 {
                return Err(Error::Protocol);
            }
            let result =
                conn.operation(|stream| confirmed(exchange(stream, &request, AUTOCOMMIT, 0), tag));
            // A successful pooled return requires DISCARD ALL, which releases
            // session locks and resets both settings. Otherwise close the socket.
            if conn
                .socket
                .stream
                .set_read_timeout(Some(io_timeout()))
                .is_ok()
            {
                conn.finish(&result);
            }
            result
        });
        timer.finish(result, |_| None)
    }
}

// A server rejection may still leave an invalid index. A lost reply could
// also mean the operation finished successfully. Never retry either case.
pub(super) fn confirmed(result: Result<Reply, Error>, tag: &[u8]) -> Result<(), Error> {
    match result {
        Ok(reply) if reply.tag == tag => Ok(()),
        Ok(_) | Err(Error::Protocol | Error::Unavailable | Error::TooManyRows) => {
            Err(Error::UnknownOutcome)
        }
        Err(error) => Err(error),
    }
}
