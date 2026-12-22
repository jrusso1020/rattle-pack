use std::io::{Read, Write};
use std::net::TcpStream;
use std::ops::ControlFlow;
use std::time::Duration;

use super::{
    exchange, prepare, query_log::Trace, query_request, synchronized, CancelToken, Connection,
    Cycle, Error, QueryKind, Row,
};

const BEGIN: Cycle = Cycle {
    success: b'T',
    failure: b'I',
    command: Some(b"BEGIN\0"),
};
const QUERY: Cycle = Cycle {
    success: b'T',
    failure: b'E',
    command: None,
};
// PostgreSQL shadows a previous mark with the same name until RELEASE.
// All three controls finish inside the enclosing transaction.
const SAVEPOINT: Cycle = Cycle {
    command: Some(b"SAVEPOINT\0"),
    ..QUERY
};
const ROLLBACK_TO: Cycle = Cycle {
    command: Some(b"ROLLBACK\0"),
    ..QUERY
};
const RELEASE: Cycle = Cycle {
    command: Some(b"RELEASE\0"),
    ..QUERY
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Active,
    Rejected,
    RollbackOnly,
}

const COMMIT: Cycle = Cycle {
    success: b'I',
    failure: b'I',
    command: Some(b"COMMIT\0"),
};
const ROLLBACK: Cycle = Cycle {
    success: b'I',
    failure: b'I',
    command: Some(b"ROLLBACK\0"),
};

/// PostgreSQL's three distinct transaction isolation levels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Isolation {
    ReadCommitted,
    RepeatableRead,
    Serializable,
}

impl Isolation {
    fn begin_sql(self) -> &'static str {
        match self {
            Self::ReadCommitted => "BEGIN ISOLATION LEVEL READ COMMITTED",
            Self::RepeatableRead => "BEGIN ISOLATION LEVEL REPEATABLE READ",
            Self::Serializable => "BEGIN ISOLATION LEVEL SERIALIZABLE",
        }
    }
}

/// An explicit transaction on a dedicated connection.
///
/// Dropping this value closes the connection. PostgreSQL then rolls back an
/// open transaction. An attempted commit consumes the value.
pub struct Transaction {
    connection: Option<Connection>,
    cancel: Option<CancelToken>,
    state: State,
    depth: u16,
    trace: Trace,
    statements: super::statement::Cache,
}

pub(super) fn read_only<T>(
    mut conn: Connection,
    read: impl FnOnce(&mut TcpStream) -> Result<T, Error>,
) -> Result<T, Error> {
    control(&mut conn.socket.stream, "BEGIN READ ONLY", BEGIN)?;
    let result = read(&mut conn.socket.stream)?;
    let rollback = control(&mut conn.socket.stream, "ROLLBACK", ROLLBACK);
    conn.finish(&rollback);
    rollback.map(|_| result)
}

pub(super) fn select(
    stream: &mut TcpStream,
    request: &[u8],
    limit: usize,
) -> Result<Vec<Row>, Error> {
    Ok(exchange(stream, request, QUERY, limit)?.rows)
}

impl Transaction {
    pub(super) fn begin(
        mut conn: Connection,
        level: Option<Isolation>,
        trace: Trace,
        statement_capacity: usize,
    ) -> Result<Self, Error> {
        control(
            &mut conn.socket.stream,
            level.map_or("BEGIN", Isolation::begin_sql),
            BEGIN,
        )?;
        Ok(Self {
            connection: Some(conn),
            state: State::Active,
            cancel: None,
            depth: 0,
            trace,
            statements: super::statement::Cache::new(statement_capacity),
        })
    }

    /// Share a handle for the running operation in this transaction. Clones
    /// share one request. A server omitting BackendKeyData cannot cancel.
    pub fn cancel_token(&mut self) -> Result<CancelToken, Error> {
        if self.state != State::Active {
            return Err(Error::TransactionAborted);
        }
        let conn = self.connection.as_ref().ok_or(Error::TransactionAborted)?;
        if conn.socket.backend.is_none() {
            return Err(Error::Unavailable);
        }
        Ok(self.cancel.get_or_insert_with(CancelToken::new).clone())
    }

    /// Limit each lock wait for the rest of this transaction. Require a
    /// positive whole number of milliseconds below the socket timeout.
    pub fn set_lock_timeout(&mut self, timeout: Duration) -> Result<(), Error> {
        self.set_timeout(Timeout::Lock, timeout)
    }

    /// Limit each subsequent statement in this transaction. A server
    /// cancellation is reported as [Error::QueryCanceled].
    pub fn set_statement_timeout(&mut self, timeout: Duration) -> Result<(), Error> {
        self.set_timeout(Timeout::Statement, timeout)
    }

    fn set_timeout(&mut self, kind: Timeout, timeout: Duration) -> Result<(), Error> {
        if self.state != State::Active {
            return Err(Error::TransactionAborted);
        }
        let request = prepare(&kind.sql(timeout)?, &[])?;
        let timer = self.trace.start(match kind {
            Timeout::Lock => QueryKind::SetLockTimeout,
            Timeout::Statement => QueryKind::SetStatementTimeout,
        });
        timer.finish(
            self.run_with(&request, 0, |reply| check_set(&reply.tag)),
            |_| None,
        )
    }

    /// Send one statement and return at most one row.
    pub fn query_one(&mut self, sql: &'static str, params: &[&[u8]]) -> Result<Option<Row>, Error> {
        let mut rows = self.query_many(sql, params, 1)?;
        Ok(rows.pop())
    }

    /// Run a static SELECT, INSERT, UPDATE, DELETE, or WITH statement.
    ///
    /// Invalid local input leaves the transaction unchanged. A server-side
    /// rejection permits explicit rollback. A protocol, transport, or result
    /// limit failure closes the session.
    pub fn query_many(
        &mut self,
        sql: &'static str,
        params: &[&[u8]],
        max_rows: usize,
    ) -> Result<Vec<Row>, Error> {
        if self.state != State::Active {
            return Err(Error::TransactionAborted);
        }
        if !is_data_statement(sql) {
            return Err(Error::InvalidInput);
        }
        let request = query_request(sql, params, max_rows)?;
        self.trace
            .start(QueryKind::Statement)
            .rows(self.run(&request, max_rows))
    }

    /// Execute one trusted, static CREATE statement inside this transaction.
    /// PostgreSQL's extended protocol rejects multiple statements at Parse.
    /// Kept separate from application queries and transaction control.
    pub fn create(&mut self, sql: &'static str) -> Result<(), Error> {
        if self.state != State::Active {
            return Err(Error::TransactionAborted);
        }
        if !sql.starts_with("CREATE ") {
            return Err(Error::InvalidInput);
        }
        let request = query_request(sql, &[], 0)?;
        let timer = self.trace.start(QueryKind::Create);
        timer.finish(self.run(&request, 0).map(|_| ()), |_| None)
    }

    /// Run a trusted renderer's SELECT on this session. The transaction can
    /// see its own writes. Never pass user input as SQL.
    pub fn select(
        &mut self,
        sql: &str,
        params: &[&[u8]],
        max_rows: usize,
    ) -> Result<Vec<Row>, Error> {
        if self.state != State::Active {
            return Err(Error::TransactionAborted);
        }
        if !super::valid_selection(sql, max_rows) {
            return Err(Error::InvalidInput);
        }
        let request = self.statements.request(sql, &super::text_fields(params)?)?;
        self.trace
            .start(QueryKind::Select)
            .rows(self.run_rendered(request, max_rows, |reply| Ok(reply.rows)))
    }

    /// PostgreSQL 16+ generic plan for a trusted generated SELECT. Only
    /// placeholders reach the server. Raw JSON may contain catalog expressions.
    pub fn explain(&mut self, sql: &str) -> Result<Vec<u8>, Error> {
        if self.state != State::Active {
            return Err(Error::TransactionAborted);
        }
        let request = super::plan_request(sql)?;
        let timer = self.trace.start(QueryKind::Explain);
        timer.finish(
            self.on_connection(|stream| super::explain(stream, &request)),
            |_| None,
        )
    }

    /// Visit rows of one trusted generated SELECT on this transaction.
    /// Keep values in Bind fields. The fetch size must be 1 through 64.
    /// Closing the cursor is part of both normal and early completion.
    pub fn stream_select<B>(
        &mut self,
        sql: &str,
        params: &[&[u8]],
        size: usize,
        mut visit: impl FnMut(Row) -> ControlFlow<B>,
    ) -> Result<ControlFlow<B>, Error> {
        if self.state != State::Active {
            return Err(Error::TransactionAborted);
        }
        let cursor = Cursor::new(sql, params, size)?;
        let timer = self.trace.start(QueryKind::Stream);
        let mut visited = 0u64;
        let cancel = self.cancel.clone();
        let result = self.on_connection(|stream| {
            cursor.read(stream, cancel.as_ref(), |row| {
                visited += 1;
                visit(row)
            })
        });
        timer.finish(result, |_| Some(visited))
    }

    /// Execute one trusted generated insert, scoped update or scoped delete with RETURNING.
    /// Only the renderer supplies SQL. Values travel in separate Bind fields.
    /// A second returned row closes the session and aborts its transaction.
    pub fn write_returning(
        &mut self,
        sql: &str,
        params: &[Option<&[u8]>],
    ) -> Result<Vec<Row>, Error> {
        self.write_returning_many(sql, params, 1)
    }

    /// Execute a trusted generated write with an explicit remaining row budget.
    /// A budget of zero allows only a write that returns no records.
    pub fn write_returning_many(
        &mut self,
        sql: &str,
        params: &[Option<&[u8]>],
        remaining: usize,
    ) -> Result<Vec<Row>, Error> {
        if self.state != State::Active {
            return Err(Error::TransactionAborted);
        }
        if remaining > super::MAX_ROWS {
            return Err(Error::InvalidInput);
        }
        let (kind, prefix) = write_command(sql, true)?;
        let request = self.statements.request(sql, params)?;
        let timer = self.trace.start(kind);
        timer.rows(self.run_rendered(request, remaining, |reply| returned(reply, prefix)))
    }

    /// Execute a trusted generated write without RETURNING. Only report the
    /// server's count after the transaction state has been confirmed.
    pub fn write_count(&mut self, sql: &str, params: &[Option<&[u8]>]) -> Result<u64, Error> {
        if self.state != State::Active {
            return Err(Error::TransactionAborted);
        }
        let (kind, prefix) = write_command(sql, false)?;
        let request = self.statements.request(sql, params)?;
        let timer = self.trace.start(kind);
        let result = self.run_rendered(request, 0, |reply| affected(&reply.tag, prefix));
        timer.finish(result, |count| Some(*count))
    }

    /// Like query_many, with None for SQL NULL.
    pub fn query_nullable(
        &mut self,
        sql: &'static str,
        params: &[Option<&[u8]>],
        max_rows: usize,
    ) -> Result<Vec<Row>, Error> {
        if self.state != State::Active {
            return Err(Error::TransactionAborted);
        }
        if !is_data_statement(sql) || max_rows > super::MAX_ROWS {
            return Err(Error::InvalidInput);
        }
        let request = super::prepare_nullable(sql, params)?;
        self.trace
            .start(QueryKind::Statement)
            .rows(self.run(&request, max_rows))
    }

    fn run_rendered<T>(
        &mut self,
        request: super::statement::Request,
        max_rows: usize,
        decode: impl FnOnce(super::Reply) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let result = self.on_connection(|stream| {
            super::exchange_from(stream, &request.bytes, QUERY, max_rows, request.phase)
                .and_then(decode)
        });
        if result.is_err() {
            self.statements.invalidate_last();
        }
        result
    }

    fn run(&mut self, request: &[u8], max_rows: usize) -> Result<Vec<Row>, Error> {
        self.run_with(request, max_rows, |reply| Ok(reply.rows))
    }

    fn run_with<T>(
        &mut self,
        request: &[u8],
        max_rows: usize,
        decode: impl FnOnce(super::Reply) -> Result<T, Error>,
    ) -> Result<T, Error> {
        self.on_connection(|stream| exchange(stream, request, QUERY, max_rows).and_then(decode))
    }

    fn on_connection<T>(
        &mut self,
        operation: impl FnOnce(&mut TcpStream) -> Result<T, Error>,
    ) -> Result<T, Error> {
        // If a row visitor unwinds, the cursor may still be open. Only a
        // confirmed completion can make this transaction committable again.
        self.require_rollback();
        let conn = self.connection.as_mut().ok_or(Error::TransactionAborted)?;
        let result = if let Some(token) = &self.cancel {
            let active = token.activate(conn.socket.backend.ok_or(Error::Unavailable)?)?;
            let result = operation(&mut conn.socket.stream);
            drop(active);
            // Even if the query won the race, never commit or run another
            // operation on a backend that a late request might still reach.
            if token.requested() && synchronized(&result) {
                return result.and(Err(Error::TransactionAborted));
            }
            result
        } else {
            operation(&mut conn.socket.stream)
        };
        match result {
            Ok(value) => {
                self.state = State::Active;
                Ok(value)
            }
            Err(
                error @ (Error::Rejected
                | Error::Constraint(_)
                | Error::LockNotAvailable
                | Error::QueryCanceled),
            ) => {
                self.state = State::Rejected;
                Err(error)
            }
            Err(error @ (Error::SerializationFailure | Error::Deadlock)) => Err(error),
            Err(error) => {
                self.connection = None;
                Err(error)
            }
        }
    }

    /// Prevent commit after an abandoned callback. Still allow full rollback.
    pub fn require_rollback(&mut self) {
        self.state = State::RollbackOnly;
    }

    /// Begin a nested scope. Only the newest mark can be used.
    pub fn begin_savepoint(&mut self) -> Result<(), Error> {
        if self.state != State::Active {
            return Err(Error::TransactionAborted);
        }
        let depth = self.depth.checked_add(1).ok_or(Error::InvalidInput)?;
        self.mark_control(QueryKind::Savepoint, "SAVEPOINT pack_scope", SAVEPOINT)?;
        self.depth = depth;
        Ok(())
    }

    /// Recover an ordinary statement rejection or undo successful commands.
    /// The mark remains active until release.
    pub fn rollback_to_savepoint(&mut self) -> Result<(), Error> {
        if self.state == State::RollbackOnly {
            return Err(Error::TransactionAborted);
        }
        if self.depth == 0 {
            return Err(Error::InvalidInput);
        }
        self.mark_control(
            QueryKind::RollbackTo,
            "ROLLBACK TO SAVEPOINT pack_scope",
            ROLLBACK_TO,
        )
    }

    /// Retain pending changes and expose the next older mark.
    pub fn release_savepoint(&mut self) -> Result<(), Error> {
        if self.state != State::Active {
            return Err(Error::TransactionAborted);
        }
        if self.depth == 0 {
            return Err(Error::InvalidInput);
        }
        self.mark_control(QueryKind::Release, "RELEASE SAVEPOINT pack_scope", RELEASE)?;
        self.depth -= 1;
        Ok(())
    }

    fn mark_control(
        &mut self,
        kind: QueryKind,
        sql: &'static str,
        cycle: Cycle,
    ) -> Result<(), Error> {
        // A control failure leaves the stack uncertain. Never resume a parent.
        self.require_rollback();
        let mut conn = self.connection.take().ok_or(Error::TransactionAborted)?;
        let timer = self.trace.start(kind);
        let result = timer.finish(control(&mut conn.socket.stream, sql, cycle), |_| None);
        if synchronized(&result) {
            self.connection = Some(conn);
        }
        result?;
        self.state = State::Active;
        Ok(())
    }

    /// Make deferred constraint violations observable before a test rolls back.
    /// PostgreSQL keeps constraints immediate for the rest of this transaction.
    pub fn check_constraints(&mut self) -> Result<(), Error> {
        if self.state != State::Active || self.depth != 0 {
            return Err(Error::TransactionAborted);
        }
        let cycle = Cycle {
            command: Some(b"SET CONSTRAINTS\0"),
            ..QUERY
        };
        let timer = self.trace.start(QueryKind::CheckConstraints);
        let result =
            self.on_connection(|stream| control(stream, "SET CONSTRAINTS ALL IMMEDIATE", cycle));
        timer.finish(result, |_| None)
    }

    /// Commit once. If the reply cannot confirm the outcome, return
    /// [Error::UnknownOutcome]. The transaction cannot be reused.
    pub fn commit(mut self) -> Result<(), Error> {
        if self.state != State::Active || self.depth != 0 {
            return Err(Error::TransactionAborted);
        }
        let mut conn = self.connection.take().ok_or(Error::TransactionAborted)?;
        let timer = self.trace.start(QueryKind::Commit);
        let result = commit_once(&mut conn.socket.stream);
        conn.finish(&result);
        timer.finish(result, |_| None)
    }

    /// Roll back the open transaction and release its connection.
    pub fn rollback(mut self) -> Result<(), Error> {
        let mut conn = self.connection.take().ok_or(Error::TransactionAborted)?;
        let timer = self.trace.start(QueryKind::Rollback);
        let result = control(&mut conn.socket.stream, "ROLLBACK", ROLLBACK);
        if !self.cancel.as_ref().is_some_and(CancelToken::requested) {
            conn.finish(&result);
        }
        timer.finish(result, |_| None)
    }
}

// A cursor never escapes the one exclusive transaction borrow. Preflight
// every packet before DECLARE so no local input failure can strand a cursor.
struct Cursor {
    open: Vec<u8>,
    fetch: Vec<u8>,
    close: Vec<u8>,
    size: usize,
}

impl Cursor {
    fn new(sql: &str, params: &[&[u8]], size: usize) -> Result<Self, Error> {
        if !super::valid_selection(sql, size) {
            return Err(Error::InvalidInput);
        }
        let declaration = format!("DECLARE pack_stream NO SCROLL CURSOR WITHOUT HOLD FOR {sql}");
        Ok(Self {
            open: prepare(&declaration, params)?,
            fetch: prepare(&format!("FETCH FORWARD {size} FROM pack_stream"), &[])?,
            close: prepare("CLOSE pack_stream", &[])?,
            size,
        })
    }

    fn read<B>(
        &self,
        stream: &mut (impl Read + Write),
        cancel: Option<&CancelToken>,
        mut visit: impl FnMut(Row) -> ControlFlow<B>,
    ) -> Result<ControlFlow<B>, Error> {
        let open = Cycle {
            command: Some(b"DECLARE CURSOR\0"),
            ..QUERY
        };
        let close = Cycle {
            command: Some(b"CLOSE CURSOR\0"),
            ..QUERY
        };
        exchange(stream, &self.open, open, 0)?;
        let result = 'scan: loop {
            if cancel.is_some_and(CancelToken::requested) {
                return Err(Error::TransactionAborted);
            }
            let page = returned(exchange(stream, &self.fetch, QUERY, self.size)?, b"FETCH ")?;
            let last = page.len() < self.size;
            for row in page {
                if cancel.is_some_and(CancelToken::requested) {
                    return Err(Error::TransactionAborted);
                }
                if let ControlFlow::Break(value) = visit(row) {
                    break 'scan ControlFlow::Break(value);
                }
            }
            if last {
                break ControlFlow::Continue(());
            }
        };
        exchange(stream, &self.close, close, 0)?;
        Ok(result)
    }
}

// These guards check the trusted renderer's shape, never arbitrary user SQL.
fn write_command(sql: &str, returning: bool) -> Result<(QueryKind, &'static [u8]), Error> {
    if sql.contains(';') || sql.contains(" RETURNING ") != returning {
        return Err(Error::InvalidInput);
    }
    if sql.starts_with("INSERT INTO ") {
        Ok((QueryKind::Insert, b"INSERT 0 "))
    } else if sql.starts_with("UPDATE ") && sql.contains(" WHERE ") {
        Ok((QueryKind::Update, b"UPDATE "))
    } else if sql.starts_with("DELETE FROM ") && sql.contains(" WHERE ") {
        Ok((QueryKind::Delete, b"DELETE "))
    } else {
        Err(Error::InvalidInput)
    }
}

fn returned(reply: super::Reply, prefix: &[u8]) -> Result<Vec<Row>, Error> {
    if affected(&reply.tag, prefix)? != reply.rows.len() as u64 {
        return Err(Error::Protocol);
    }
    Ok(reply.rows)
}

fn affected(tag: &[u8], prefix: &[u8]) -> Result<u64, Error> {
    let digits = tag
        .strip_prefix(prefix)
        .and_then(|s| s.strip_suffix(&[0]))
        .ok_or(Error::Protocol)?;
    if digits.is_empty() || (digits.len() > 1 && digits[0] == b'0') {
        return Err(Error::Protocol);
    }
    digits.iter().try_fold(0u64, |n, byte| {
        if !byte.is_ascii_digit() {
            return Err(Error::Protocol);
        }
        n.checked_mul(10)
            .and_then(|v| v.checked_add((byte - b'0') as u64))
            .ok_or(Error::Protocol)
    })
}

enum Timeout {
    Lock,
    Statement,
}

impl Timeout {
    fn sql(&self, timeout: Duration) -> Result<String, Error> {
        if timeout.is_zero() || timeout >= super::io_timeout() {
            return Err(Error::InvalidInput);
        }
        let ms = timeout.as_millis() as u64;
        if Duration::from_millis(ms) != timeout {
            return Err(Error::InvalidInput);
        }
        // SET LOCAL accepts a literal here. Only this bounded integer enters SQL.
        Ok(match self {
            Self::Lock => format!("SET LOCAL lock_timeout = {ms}"),
            Self::Statement => format!("SET LOCAL statement_timeout = {ms}"),
        })
    }
}

fn check_set(tag: &[u8]) -> Result<(), Error> {
    if tag == b"SET\0" {
        Ok(())
    } else {
        Err(Error::Protocol)
    }
}

fn is_data_statement(sql: &str) -> bool {
    let sql = sql.trim_start_matches(|ch: char| ch.is_ascii_whitespace());
    let end = sql
        .as_bytes()
        .iter()
        .position(|byte| !byte.is_ascii_alphabetic())
        .unwrap_or(sql.len());
    let verb = &sql.as_bytes()[..end];
    verb.eq_ignore_ascii_case(b"SELECT")
        || verb.eq_ignore_ascii_case(b"INSERT")
        || verb.eq_ignore_ascii_case(b"UPDATE")
        || verb.eq_ignore_ascii_case(b"DELETE")
        || verb.eq_ignore_ascii_case(b"WITH")
}

fn control<S: Read + Write>(stream: &mut S, sql: &'static str, cycle: Cycle) -> Result<(), Error> {
    let request = prepare(sql, &[])?;
    exchange(stream, &request, cycle, 0)?;
    Ok(())
}

fn commit_once<S: Read + Write>(stream: &mut S) -> Result<(), Error> {
    let request = prepare("COMMIT", &[])?;
    match exchange(stream, &request, COMMIT, 0) {
        Ok(_) => Ok(()),
        Err(
            error @ (Error::Rejected
            | Error::Constraint(_)
            | Error::SerializationFailure
            | Error::Deadlock
            | Error::LockNotAvailable
            | Error::QueryCanceled),
        ) => Err(error),
        Err(Error::TransactionAborted) => Err(Error::TransactionAborted),
        Err(_) => Err(Error::UnknownOutcome),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Wire<'a> {
        reply: &'a [u8],
        sent: Vec<u8>,
        fail_write: bool,
    }

    impl<'a> Read for Wire<'a> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.reply.read(buf)
        }
    }

    impl<'a> Write for Wire<'a> {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if self.fail_write {
                return Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe));
            }
            self.sent.extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn attempted_commit(reply: &[u8], fail_write: bool) -> (Result<(), Error>, Vec<u8>) {
        let mut wire = Wire {
            reply,
            sent: Vec::new(),
            fail_write,
        };
        (commit_once(&mut wire), wire.sent)
    }

    #[test]
    fn commit_reports_acknowledged_rejected_and_unknown_outcomes() {
        let complete = b"1\0\0\0\x042\0\0\0\x04C\0\0\0\x0bCOMMIT\0Z\0\0\0\x05I";
        let (result, sent) = attempted_commit(complete, false);
        assert!(result == Ok(()));
        assert!(sent == prepare("COMMIT", &[]).unwrap());

        let rolled_back = b"1\0\0\0\x042\0\0\0\x04C\0\0\0\x0dROLLBACK\0Z\0\0\0\x05I";
        assert!(attempted_commit(rolled_back, false).0 == Err(Error::TransactionAborted));

        let rejected = b"E\0\0\0\x0cC40001\0\0Z\0\0\0\x05I";
        assert!(attempted_commit(rejected, false).0 == Err(Error::SerializationFailure));
        let unknown = b"E\0\0\0\x0cC40003\0\0Z\0\0\0\x05I";
        assert!(attempted_commit(unknown, false).0 == Err(Error::UnknownOutcome));

        let (result, sent) = attempted_commit(&complete[..complete.len() - 6], false);
        assert!(result == Err(Error::UnknownOutcome));
        assert!(sent == prepare("COMMIT", &[]).unwrap());
        let invalid_ready = b"1\0\0\0\x042\0\0\0\x04C\0\0\0\x0bCOMMIT\0Z\0\0\0\x05T";
        assert!(attempted_commit(invalid_ready, false).0 == Err(Error::UnknownOutcome));
        assert!(attempted_commit(complete, true).0 == Err(Error::UnknownOutcome));
    }

    #[test]
    fn isolation_levels_are_single_begin_commands_requiring_active_status() {
        let active = b"1\0\0\0\x042\0\0\0\x04C\0\0\0\x0aBEGIN\0Z\0\0\0\x05T";
        let idle = b"1\0\0\0\x042\0\0\0\x04C\0\0\0\x0aBEGIN\0Z\0\0\0\x05I";
        for (level, expected) in [
            (
                Isolation::ReadCommitted,
                "BEGIN ISOLATION LEVEL READ COMMITTED",
            ),
            (
                Isolation::RepeatableRead,
                "BEGIN ISOLATION LEVEL REPEATABLE READ",
            ),
            (
                Isolation::Serializable,
                "BEGIN ISOLATION LEVEL SERIALIZABLE",
            ),
        ] {
            let mut wire = Wire {
                reply: active,
                sent: Vec::new(),
                fail_write: false,
            };
            assert_eq!(control(&mut wire, level.begin_sql(), BEGIN), Ok(()));
            assert_eq!(wire.sent, prepare(expected, &[]).unwrap());
            wire.reply = idle;
            assert_eq!(
                control(&mut wire, level.begin_sql(), BEGIN),
                Err(Error::Protocol)
            );
        }
    }

    #[test]
    fn lock_and_cancel_errors_require_synchronized_replies_and_hide_server_text() {
        for (code, expected) in [
            ("55P03", Error::LockNotAvailable),
            ("57014", Error::QueryCanceled),
        ] {
            let rejected = format!("E\0\0\0\x15Mprivate\0C{code}\0\0Z\0\0\0\x05E");
            let result = super::super::receive(&mut rejected.as_bytes(), QUERY, 1);
            assert_eq!(result.as_ref().err(), Some(&expected));
            assert!(synchronized(&result));

            let idle = format!("E\0\0\0\x0cC{code}\0\0Z\0\0\0\x05I");
            assert!(matches!(
                super::super::receive(&mut idle.as_bytes(), QUERY, 1),
                Err(Error::Protocol)
            ));
            assert_eq!(attempted_commit(idle.as_bytes(), false).0, Err(expected));
            assert_eq!(
                attempted_commit(&idle.as_bytes()[..idle.len() - 6], false).0,
                Err(Error::UnknownOutcome)
            );
        }
    }

    #[test]
    fn timeout_budgets_never_round_to_zero_or_exceed_the_socket_budget() {
        for ms in [1, 2000, 2999] {
            assert_eq!(
                Timeout::Lock.sql(Duration::from_millis(ms)).unwrap(),
                format!("SET LOCAL lock_timeout = {ms}")
            );
        }
        assert_eq!(
            Timeout::Statement.sql(Duration::from_millis(500)).unwrap(),
            "SET LOCAL statement_timeout = 500"
        );
        for invalid in [
            Duration::ZERO,
            Duration::from_nanos(1),
            Duration::from_micros(1500),
            Duration::from_secs(3),
            Duration::MAX,
        ] {
            assert_eq!(Timeout::Lock.sql(invalid), Err(Error::InvalidInput));
            assert_eq!(Timeout::Statement.sql(invalid), Err(Error::InvalidInput));
        }
        assert!(check_set(b"SET\0").is_ok());
        assert_eq!(check_set(b"SELECT 1\0"), Err(Error::Protocol));
        assert_eq!(check_set(b"SET"), Err(Error::Protocol));
    }

    #[test]
    fn cursor_requests_bound_fetches_and_confirm_close_before_returning_a_break() {
        for size in [0, 65] {
            assert!(matches!(
                Cursor::new("SELECT 1", &[], size),
                Err(Error::InvalidInput)
            ));
        }
        for bad in ["DELETE FROM jobs", "SELECT 1; SELECT 2"] {
            assert!(matches!(Cursor::new(bad, &[], 1), Err(Error::InvalidInput)));
        }
        let value = b"Sam's $1";
        let cursor = Cursor::new("SELECT $1::text", &[value], 1).unwrap();
        let open = b"1\0\0\0\x042\0\0\0\x04C\0\0\0\x13DECLARE CURSOR\0Z\0\0\0\x05T";
        let page =
            b"1\0\0\0\x042\0\0\0\x04D\0\0\0\x0b\0\x01\0\0\0\x01aC\0\0\0\x0cFETCH 1\0Z\0\0\0\x05T";
        let close = b"1\0\0\0\x042\0\0\0\x04C\0\0\0\x11CLOSE CURSOR\0Z\0\0\0\x05T";
        let response = [open.as_slice(), page, close].concat();
        let mut wire = Wire {
            reply: &response,
            sent: Vec::new(),
            fail_write: false,
        };
        assert_eq!(
            cursor.read(&mut wire, None, |_| ControlFlow::Break(7)),
            Ok(ControlFlow::Break(7))
        );
        assert_eq!(
            wire.sent,
            [
                prepare(
                    "DECLARE pack_stream NO SCROLL CURSOR WITHOUT HOLD FOR SELECT $1::text",
                    &[value]
                )
                .unwrap(),
                prepare("FETCH FORWARD 1 FROM pack_stream", &[]).unwrap(),
                prepare("CLOSE pack_stream", &[]).unwrap(),
            ]
            .concat()
        );
        assert!(wire.reply.is_empty());

        // A failed close supersedes the consumer's break value.
        let wrong_close = [open.as_slice(), page, open].concat();
        wire.reply = &wrong_close;
        assert_eq!(
            cursor.read(&mut wire, None, |_| ControlFlow::Break(7)),
            Err(Error::Protocol)
        );
        // Refuse to deliver a row if its FETCH count was inconsistent.
        let mut wrong_count = response.clone();
        let n = wrong_count
            .windows(7)
            .position(|s| s == b"FETCH 1")
            .unwrap();
        wrong_count[n + 6] = b'0';
        wire.reply = &wrong_count;
        assert_eq!(
            cursor.read::<()>(&mut wire, None, |_| panic!("unconfirmed row")),
            Err(Error::Protocol)
        );
    }

    #[test]
    fn controls_require_their_expected_tag_and_transaction_status() {
        let begin = b"1\0\0\0\x042\0\0\0\x04C\0\0\0\x0aBEGIN\0Z\0\0\0\x05T";
        let mut wire = Wire {
            reply: begin,
            sent: Vec::new(),
            fail_write: false,
        };
        assert!(control(&mut wire, "BEGIN", BEGIN) == Ok(()));
        assert!(wire.sent == prepare("BEGIN", &[]).unwrap());
        wire.reply = begin;
        assert!(control(&mut wire, "ROLLBACK", ROLLBACK) == Err(Error::Protocol));

        let query_error = b"E\0\0\0\x0cC23505\0\0Z\0\0\0\x05E";
        assert!(
            super::super::receive(&mut query_error.as_slice(), QUERY, 1)
                == Err(Error::Constraint(super::super::Violation::new(
                    super::super::Constraint::Unique
                )))
        );
        assert!(
            super::super::receive(&mut query_error.as_slice(), COMMIT, 0) == Err(Error::Protocol)
        );
    }

    #[test]
    fn savepoint_controls_validate_each_tag_and_require_an_active_session() {
        let saved = b"1\0\0\0\x042\0\0\0\x04C\0\0\0\x0eSAVEPOINT\0Z\0\0\0\x05T";
        let rewound = b"1\0\0\0\x042\0\0\0\x04C\0\0\0\x0dROLLBACK\0Z\0\0\0\x05T";
        let released = b"1\0\0\0\x042\0\0\0\x04C\0\0\0\x0cRELEASE\0Z\0\0\0\x05T";
        for (cmd, tag, response, wrong) in [
            (
                "SAVEPOINT pack_scope",
                SAVEPOINT,
                saved.as_slice(),
                released.as_slice(),
            ),
            (
                "ROLLBACK TO SAVEPOINT pack_scope",
                ROLLBACK_TO,
                rewound,
                saved,
            ),
            ("RELEASE SAVEPOINT pack_scope", RELEASE, released, rewound),
        ] {
            let mut wire = Wire {
                reply: response,
                sent: vec![],
                fail_write: false,
            };
            assert_eq!(control(&mut wire, cmd, tag), Ok(()));
            assert_eq!(wire.sent, prepare(cmd, &[]).unwrap());
            wire.reply = wrong;
            assert_eq!(control(&mut wire, cmd, tag), Err(Error::Protocol));
            for status in *b"IE" {
                let mut invalid = response.to_vec();
                *invalid.last_mut().unwrap() = status;
                let mut bad = Wire {
                    reply: &invalid,
                    sent: vec![],
                    fail_write: false,
                };
                assert_eq!(control(&mut bad, cmd, tag), Err(Error::Protocol));
            }
            wire.reply = b"E\0\0\0\x0cC42601\0\0Z\0\0\0\x05E";
            assert_eq!(control(&mut wire, cmd, tag), Err(Error::Rejected));
            wire.fail_write = true;
            assert_eq!(control(&mut wire, cmd, tag), Err(Error::Unavailable));
            assert!(!is_data_statement(cmd));
        }
    }

    #[test]
    fn late_or_unconfirmed_cancellation_never_leaves_a_committable_write() {
        use super::super::{Backend, Socket};
        use std::net::TcpListener;

        for unexpected_reply in [false, true] {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let addr = listener.local_addr().unwrap();
            let conn = Connection::open(None, || {
                Ok(Socket {
                    stream: TcpStream::connect(addr).unwrap(),
                    backend: None,
                })
            })
            .unwrap();
            let (_original, _) = listener.accept().unwrap();
            let mut tx = Transaction {
                connection: Some(conn),
                state: State::Active,
                cancel: None,
                depth: 0,
                trace: Trace::default(),
                statements: super::super::statement::Cache::new(0),
            };
            assert!(matches!(tx.cancel_token(), Err(Error::Unavailable)));
            tx.connection.as_mut().unwrap().socket.backend = Some(Backend {
                port: addr.port(),
                key: *b"12345678",
            });
            let token = tx.cancel_token().unwrap();
            let server = std::thread::spawn(move || {
                let (mut socket, _) = listener.accept().unwrap();
                let mut packet = [0; 16];
                socket.read_exact(&mut packet).unwrap();
                assert_eq!(&packet, b"\0\0\0\x10\x04\xd2\x16\x2e12345678");
                if unexpected_reply {
                    socket.write_all(b"?").unwrap();
                }
            });
            // The original write has already succeeded on the server when
            // the request arrives, so it cannot yield SQLSTATE 57014.
            let result = tx.on_connection(|_| {
                let expected = if unexpected_reply {
                    Err(Error::Protocol)
                } else {
                    Ok(true)
                };
                assert_eq!(token.cancel_query(), expected);
                Ok(1)
            });
            server.join().unwrap();
            assert_eq!(result, Err(Error::TransactionAborted));
            assert_eq!(tx.commit(), Err(Error::TransactionAborted));
        }
    }

    #[test]
    fn savepoint_errors_never_reactivate_a_lost_or_rollback_only_session() {
        let mut tx = Transaction {
            connection: None,
            state: State::Active,
            cancel: None,
            depth: 0,
            trace: Trace::default(),
            statements: super::super::statement::Cache::new(0),
        };
        assert_eq!(tx.release_savepoint(), Err(Error::InvalidInput));
        assert_eq!(tx.rollback_to_savepoint(), Err(Error::InvalidInput));
        tx.depth = u16::MAX;
        assert_eq!(tx.begin_savepoint(), Err(Error::InvalidInput));
        assert_eq!(tx.state, State::Active);
        tx.state = State::Rejected;
        assert_eq!(tx.begin_savepoint(), Err(Error::TransactionAborted));
        assert_eq!(tx.release_savepoint(), Err(Error::TransactionAborted));
        assert_eq!(tx.rollback_to_savepoint(), Err(Error::TransactionAborted));
        assert_eq!(tx.state, State::RollbackOnly);
        assert_eq!(tx.rollback_to_savepoint(), Err(Error::TransactionAborted));
        assert_eq!(tx.commit(), Err(Error::TransactionAborted));
    }

    #[test]
    fn generated_deletes_require_scope_and_returning_before_io() {
        let mut tx = Transaction {
            connection: None,
            state: State::Active,
            cancel: None,
            depth: 0,
            trace: Trace::default(),
            statements: super::super::statement::Cache::new(0),
        };
        for sql in [
            "DELETE FROM items RETURNING id",
            "DELETE FROM items WHERE id = $1",
            "DELETE FROM items WHERE id = $1 RETURNING id;",
        ] {
            assert_eq!(tx.write_returning(sql, &[]), Err(Error::InvalidInput));
        }
        assert_eq!(tx.state, State::Active);
    }

    #[test]
    fn returning_checks_the_command_and_exact_row_count() {
        let reply = |tag: &[u8]| super::super::Reply {
            rows: vec![vec![Some(b"1".to_vec())]],
            tag: tag.to_vec(),
        };
        assert_eq!(
            returned(reply(b"INSERT 0 1\0"), b"INSERT 0 ")
                .unwrap()
                .len(),
            1
        );
        for tag in [
            b"UPDATE 0\0".as_slice(),
            b"UPDATE 2\0",
            b"DELETE 1\0",
            b"UPDATE x\0",
        ] {
            assert_eq!(returned(reply(tag), b"UPDATE "), Err(Error::Protocol));
        }
        let mut tx = Transaction {
            connection: None,
            state: State::Active,
            cancel: None,
            depth: 0,
            trace: Trace::default(),
            statements: super::super::statement::Cache::new(0),
        };
        let sql = "DELETE FROM items WHERE id = $1 RETURNING id";
        assert_eq!(
            tx.write_returning_many(sql, &[], 65),
            Err(Error::InvalidInput)
        );
        assert_eq!(
            tx.write_returning_many("DELETE FROM items RETURNING id", &[], 1),
            Err(Error::InvalidInput)
        );
        assert_eq!(tx.state, State::Active);
    }

    #[test]
    fn bulk_counts_require_an_exact_tag_and_canonical_count() {
        let (_, insert) = write_command("INSERT INTO t (id) VALUES ($1)", false).unwrap();
        assert_eq!(affected(b"INSERT 0 0\0", insert), Ok(0));
        assert_eq!(affected(b"INSERT 0 16\0", insert), Ok(16));
        for tag in [
            b"INSERT 1 2\0".as_slice(),
            b"INSERT 0 \0",
            b"INSERT 0 1",
            b"INSERT 0 01\0",
            b"INSERT 0 -1\0",
            b"INSERT 0 1 \0",
            b"INSERT 0 18446744073709551616\0",
            b"UPDATE 1\0",
        ] {
            assert_eq!(affected(tag, insert), Err(Error::Protocol));
        }
        let (_, update) = write_command("UPDATE t SET x = $1 WHERE y = $2", false).unwrap();
        let (_, delete) = write_command("DELETE FROM t WHERE id = $1", false).unwrap();
        assert_eq!(affected(b"UPDATE 4294967296\0", update), Ok(4294967296));
        assert_eq!(affected(b"DELETE 77\0", delete), Ok(77));
        for sql in [
            "DELETE FROM t",
            "UPDATE t SET x = $1",
            "SELECT 1",
            "COMMIT",
            "DELETE FROM t WHERE id = $1 RETURNING id",
            "DELETE FROM t WHERE id = $1;",
        ] {
            assert_eq!(write_command(sql, false), Err(Error::InvalidInput));
        }
    }

    #[test]
    fn transaction_query_entry_point_excludes_transaction_control_sql() {
        assert!(is_data_statement(" \n\tSelect 1"));
        assert!(is_data_statement(
            "UPDATE tickets SET status = $1 RETURNING id"
        ));
        assert!(!is_data_statement(" COMMIT"));
        assert!(!is_data_statement("rollback"));
        assert!(!is_data_statement("-- begins after a comment\nBEGIN"));
    }
}
