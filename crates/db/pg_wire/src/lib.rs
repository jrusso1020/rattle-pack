//! Bounded PostgreSQL v3 queries on private loopback or via a trusted local TLS proxy.

#[cfg_attr(feature = "rust-compat", path = "rust_compat.rs")]
mod verified;

mod cancel;
mod index;
pub use cancel::CancelToken;
mod pool;
use pool::{Connection, Pool, Socket};
pub use pool::{PoolOptions, PoolStats};
mod query_log;
pub use query_log::{QueryBatch, QueryEvent, QueryKind, QueryLog, QueryOutcome};

mod statement;
use statement::unnamed as prepare_nullable;
mod transaction;
mod transport;
use transport::{Endpoint, Stream};

pub use transaction::{Isolation, Transaction};

use std::io::{Read, Write};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Constraint {
    Unique,
    ForeignKey,
    NotNull,
    Check,
    Exclusion,
}

/// A constraint category with optional private PostgreSQL object identity.
/// Formatting never includes names, statements, server text or rejected values.
#[derive(PartialEq, Eq)]
pub struct Violation {
    pub kind: Constraint,
    identity: Option<[Vec<u8>; 3]>,
}

impl Violation {
    fn new(kind: Constraint) -> Self {
        Self {
            kind,
            identity: None,
        }
    }

    /// Require all three identifiers. No suffix, substring or case folding.
    pub fn matches(&self, schema: &str, table: &str, constraint: &str) -> bool {
        self.identity.as_ref().is_some_and(|names| {
            names[0] == schema.as_bytes()
                && names[1] == table.as_bytes()
                && names[2] == constraint.as_bytes()
        })
    }
}

impl std::fmt::Debug for Violation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&self.kind, f)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    InvalidInput,
    Unavailable,
    /// No pool slot became available within the checkout wait budget.
    PoolTimeout,
    /// The configured number of waiting callers was already reached.
    PoolQueueFull,
    UnsupportedAuthentication,
    Rejected,
    Constraint(Violation),
    SerializationFailure,
    Deadlock,
    /// SQLSTATE 55P03, including NOWAIT conflicts and lock timeouts.
    LockNotAvailable,
    /// SQLSTATE 57014, including statement deadlines and external cancellation.
    QueryCanceled,
    Protocol,
    TooManyRows,
    /// The transaction cannot continue. A failed session can only be rolled back or dropped.
    TransactionAborted,
    /// PostgreSQL reported an uncertain outcome, or a commit could not be confirmed.
    UnknownOutcome,
}

/// Raw text fields in column order. SQL NULL is distinct from an empty field.
pub type Row = Vec<Option<Vec<u8>>>;

/// Maximum number of rows retained for one query.
pub const MAX_ROWS: usize = 64;

fn io_timeout() -> Duration {
    Duration::from_secs(3)
}

/// Connection settings. Calls start fresh sessions unless pooling is enabled.
#[derive(Clone)]
pub struct LocalRepo<'a> {
    endpoint: Endpoint,
    database: &'a str,
    user: &'a str,
    trace: query_log::Trace,
    statement_capacity: usize,
    retain_statements: bool,
    pool: Option<Arc<Pool>>,
    cancel_listener: Option<Arc<dyn Fn(CancelToken) + Send + Sync>>,
}

impl<'a> LocalRepo<'a> {
    pub fn new(port: u16, database: &'a str, user: &'a str) -> Result<Self, Error> {
        if port == 0 {
            return Err(Error::InvalidInput);
        }
        Self::at(Endpoint::Loopback(port), database, user)
    }

    /// The configured TCP port for clients that reconnect on loopback.
    /// A Unix proxy has no corresponding loopback endpoint.
    pub fn loopback_port(&self) -> Option<u16> {
        match &self.endpoint {
            Endpoint::Loopback(port) => Some(*port),
            #[cfg(unix)]
            Endpoint::Proxy(_) => None,
        }
    }

    /// The private Unix socket must belong to a trusted proxy configured for
    /// PostgreSQL TLS, server name and chain verification and a client key.
    #[cfg(unix)]
    pub fn via_mtls_proxy(socket: &str, database: &'a str, user: &'a str) -> Result<Self, Error> {
        if !socket.starts_with('/') || socket.ends_with('/') || socket.as_bytes().contains(&0) {
            return Err(Error::InvalidInput);
        }
        Self::at(Endpoint::Proxy(Arc::new(socket.to_owned())), database, user)
    }

    fn at(endpoint: Endpoint, database: &'a str, user: &'a str) -> Result<Self, Error> {
        if !valid_name(user) || !valid_name(database) {
            return Err(Error::InvalidInput);
        }
        Ok(Self {
            endpoint,
            database,
            user,
            trace: query_log::Trace::default(),
            statement_capacity: 0,
            retain_statements: false,
            pool: None,
            cancel_listener: None,
        })
    }

    /// Create a new lazy pool of 1 to 64 connections. Clones share it.
    /// A zero wait fails immediately when all slots are occupied.
    pub fn with_pool(&self, capacity: usize, wait: Duration) -> Result<Self, Error> {
        self.with_pool_options(PoolOptions::new(capacity, wait))
    }

    /// Create a distinct pool with optional admission and idle limits.
    pub fn with_pool_options(&self, options: PoolOptions) -> Result<Self, Error> {
        Ok(Self {
            pool: Some(Pool::new(options)?),
            ..self.clone()
        })
    }

    /// Snapshot of this client's pool, if enabled.
    pub fn pool_stats(&self) -> Option<PoolStats> {
        self.pool.as_ref().map(|pool| pool.stats())
    }

    /// Return a new client with the same settings, recording to this log.
    pub fn with_query_log(&self, log: &QueryLog) -> Self {
        Self {
            trace: query_log::Trace::new(log),
            ..self.clone()
        }
    }

    /// Register a fresh token after checkout, once per standalone call or
    /// transaction. The listener runs synchronously before the first command.
    /// Forward the token to another thread and return without waiting.
    pub fn with_cancel_listener(
        &self,
        listener: impl Fn(CancelToken) + Send + Sync + 'static,
    ) -> Self {
        Self {
            cancel_listener: Some(Arc::new(listener)),
            ..self.clone()
        }
    }

    /// Return a client with a cache for generated reads and writes on each
    /// transaction connection. Zero disables reuse. The maximum is 64.
    pub fn with_statement_cache(&self, capacity: usize) -> Result<Self, Error> {
        if capacity > statement::MAX_CAPACITY {
            return Err(Error::InvalidInput);
        }
        Ok(Self {
            statement_capacity: capacity,
            retain_statements: false,
            ..self.clone()
        })
    }

    /// Opt in to retaining up to 64 generated statements per pooled socket
    /// across explicit transactions. Requires a pool and positive capacity.
    pub fn with_pooled_statement_cache(&self, capacity: usize) -> Result<Self, Error> {
        if self.pool.is_none() || capacity == 0 {
            return Err(Error::InvalidInput);
        }
        let mut db = self.with_statement_cache(capacity)?;
        db.retain_statements = true;
        Ok(db)
    }

    /// Use a fixed SQL statement with $1, $2, ... placeholders. Parameters
    /// are sent separately in text format. The server must infer their types.
    /// A connection error after sending a write can mean the write committed.
    pub fn query_one(&self, sql: &'static str, params: &[&[u8]]) -> Result<Option<Row>, Error> {
        let mut rows = self.query_many(sql, params, 1)?;
        Ok(rows.pop())
    }

    /// Run a standalone query with an inclusive result cap up to [MAX_ROWS].
    /// If an implicit write fails after it was sent, it may have committed.
    pub fn query_many(
        &self,
        sql: &'static str,
        params: &[&[u8]],
        max_rows: usize,
    ) -> Result<Vec<Row>, Error> {
        let request = query_request(sql, params, max_rows)?;
        self.autocommit(request, max_rows)
    }

    /// Static statement with nullable parameters. None binds SQL NULL.
    pub fn query_nullable(
        &self,
        sql: &'static str,
        params: &[Option<&[u8]>],
        max_rows: usize,
    ) -> Result<Vec<Row>, Error> {
        if max_rows > MAX_ROWS {
            return Err(Error::InvalidInput);
        }
        self.autocommit(prepare_nullable(sql, params)?, max_rows)
    }

    /// Execute a trusted renderer's SELECT in a fresh read-only transaction.
    /// Never supply request text as SQL. The prefix check only catches mistakes.
    pub fn select(&self, sql: &str, params: &[&[u8]], max_rows: usize) -> Result<Vec<Row>, Error> {
        let request = select_request(sql, params, max_rows)?;
        let timer = self.trace.start(QueryKind::Select);
        timer.rows(self.connect().and_then(|stream| {
            transaction::read_only(stream, |stream| {
                transaction::select(stream, &request, max_rows)
            })
        }))
    }

    /// PostgreSQL 16+ generic plan for a trusted generated SELECT with placeholders.
    /// No parameter values are sent. Raw JSON may contain catalog expressions.
    pub fn explain(&self, sql: &str) -> Result<Vec<u8>, Error> {
        let request = plan_request(sql)?;
        let timer = self.trace.start(QueryKind::Explain);
        let result = self
            .connect()
            .and_then(|stream| transaction::read_only(stream, |stream| explain(stream, &request)));
        timer.finish(result, |_| None)
    }

    fn autocommit(&self, request: Vec<u8>, max_rows: usize) -> Result<Vec<Row>, Error> {
        let timer = self.trace.start(QueryKind::Statement);
        timer.rows(self.connect().and_then(|mut conn| {
            let result = conn.operation(|stream| {
                exchange(stream, &request, AUTOCOMMIT, max_rows).map(|reply| reply.rows)
            });
            conn.finish(&result);
            result
        }))
    }

    /// Open a private session and begin one explicit transaction.
    pub fn begin(&self) -> Result<Transaction, Error> {
        self.begin_transaction(None)
    }

    /// Start a private transaction with an explicit isolation level.
    pub fn begin_at(&self, level: Isolation) -> Result<Transaction, Error> {
        self.begin_transaction(Some(level))
    }

    fn begin_transaction(&self, level: Option<Isolation>) -> Result<Transaction, Error> {
        let trace = self.trace.transaction();
        let timer = trace.start(QueryKind::Begin);
        let retain = if self.retain_statements {
            self.statement_capacity
        } else {
            0
        };
        let result = self
            .checkout(retain)
            .and_then(|stream| Transaction::begin(stream, level, trace, self.statement_capacity));
        timer.finish(result, |_| None)
    }

    fn connect(&self) -> Result<Connection, Error> {
        self.checkout(0)
    }

    fn checkout(&self, retain: usize) -> Result<Connection, Error> {
        let mut conn = Connection::open(self.pool.as_ref(), || self.open_socket())?;
        conn.configure_cache(retain)?;
        if let Some(listener) = &self.cancel_listener {
            listener(conn.cancel_token()?);
        }
        Ok(conn)
    }

    fn open_socket(&self) -> Result<Socket, Error> {
        let mut stream = self.endpoint.open()?;
        let mut start = b"\0\x03\0\0user\0".to_vec();
        start.extend_from_slice(self.user.as_bytes());
        start.extend_from_slice(b"\0database\0");
        start.extend_from_slice(self.database.as_bytes());
        start.extend_from_slice(b"\0client_encoding\0UTF8\0\0");
        let mut packet = Vec::new();
        message(&mut packet, &start);
        stream.write_all(&packet).map_err(|_| Error::Unavailable)?;
        let backend = authenticate(&mut stream)?.map(|key| Backend {
            endpoint: self.endpoint.clone(),
            key,
        });
        #[cfg(unix)]
        if matches!(self.endpoint, Endpoint::Proxy(_)) {
            check_proxy_session(&mut stream)?;
        }
        Ok(Socket {
            stream,
            backend,
            statements: None,
        })
    }
}

// Protocol 3.0 supplies a process ID and a private key, each four bytes.
#[derive(Clone)]
struct Backend {
    endpoint: Endpoint,
    key: [u8; 8],
}

// Catch an accidentally plaintext endpoint or a missing client certificate
// before handing the socket to a caller. The proxy must verify the server.
#[cfg(unix)]
fn check_proxy_session(stream: &mut Stream) -> Result<(), Error> {
    let query = prepare(
        "SELECT ssl AND client_dn IS NOT NULL AND version IN ('TLSv1.2', 'TLSv1.3')
         FROM pg_catalog.pg_stat_ssl WHERE pid = pg_catalog.pg_backend_pid()",
        &[],
    )?;
    let reply = exchange(stream, &query, AUTOCOMMIT, 1)?;
    if reply.tag != b"SELECT 1\0" || reply.rows != [vec![Some(b"t".to_vec())]] {
        return Err(Error::UnsupportedAuthentication);
    }
    Ok(())
}

// Generic planning requires the original placeholders with no Bind values.
// Never use this simple Query packet for arbitrary SQL or interpolate a value.
fn plan_request(sql: &str) -> Result<Vec<u8>, Error> {
    const PREFIX: &str = "EXPLAIN (GENERIC_PLAN, FORMAT JSON) ";
    if !valid_selection(sql, 1) || sql.as_bytes().contains(&0) || sql.len() + PREFIX.len() > 8192 {
        return Err(Error::InvalidInput);
    }
    let mut packet = vec![b'Q'];
    message(&mut packet, format!("{PREFIX}{sql}\0").as_bytes());
    Ok(packet)
}

fn explain(stream: &mut Stream, request: &[u8]) -> Result<Vec<u8>, Error> {
    stream.write_all(request).map_err(|_| Error::Unavailable)?;
    plan_response(stream)
}

fn plan_response(stream: &mut impl Read) -> Result<Vec<u8>, Error> {
    let cycle = Cycle {
        success: b'T',
        failure: b'E',
        command: Some(b"EXPLAIN\0"),
    };
    let mut reply = receive_from(stream, cycle, 1, Phase::DescribePlan)?;
    let mut fields = reply.rows.pop().ok_or(Error::Protocol)?;
    if fields.len() != 1 {
        return Err(Error::Protocol);
    }
    fields.pop().flatten().ok_or(Error::Protocol)
}

fn valid_selection(sql: &str, max_rows: usize) -> bool {
    (1..=MAX_ROWS).contains(&max_rows)
        && sql.len() <= 8192
        && sql.starts_with("SELECT ")
        && !sql.contains(';')
}

fn select_request(sql: &str, params: &[&[u8]], max_rows: usize) -> Result<Vec<u8>, Error> {
    if !valid_selection(sql, max_rows) {
        return Err(Error::InvalidInput);
    }
    query_request(sql, params, max_rows)
}

fn query_request(sql: &str, params: &[&[u8]], max_rows: usize) -> Result<Vec<u8>, Error> {
    if max_rows > MAX_ROWS {
        return Err(Error::InvalidInput);
    }
    prepare(sql, params)
}

fn synchronized<T>(result: &Result<T, Error>) -> bool {
    matches!(
        result,
        Ok(_)
            | Err(Error::Rejected
                | Error::Constraint(_)
                | Error::SerializationFailure
                | Error::LockNotAvailable
                | Error::QueryCanceled
                | Error::Deadlock
                | Error::TransactionAborted)
    )
}

fn terminate<W: Write>(stream: &mut W) {
    let _ = stream.write_all(b"X\0\0\0\x04");
}

fn valid_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 63 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

// All callers bound the payload before converting the length.
fn message(packet: &mut Vec<u8>, body: &[u8]) {
    packet.extend_from_slice(&((body.len() + 4) as u32).to_be_bytes());
    packet.extend_from_slice(body);
}

fn prepare(sql: &str, params: &[&[u8]]) -> Result<Vec<u8>, Error> {
    prepare_nullable(sql, &text_fields(params)?)
}

fn text_fields<'a>(params: &[&'a [u8]]) -> Result<Vec<Option<&'a [u8]>>, Error> {
    if params.len() > 16 {
        return Err(Error::InvalidInput);
    }
    Ok(params.iter().copied().map(Some).collect())
}

fn take<'a>(bytes: &mut &'a [u8], n: usize) -> Result<&'a [u8], Error> {
    if n > bytes.len() {
        return Err(Error::Protocol);
    }
    let (field, tail) = bytes.split_at(n);
    *bytes = tail;
    Ok(field)
}

fn row(mut bytes: &[u8]) -> Result<Row, Error> {
    let count = take(&mut bytes, 2)?;
    let n = u16::from_be_bytes([count[0], count[1]]);
    if n > 64 {
        return Err(Error::Protocol);
    }
    let mut columns = Vec::new();
    for _ in 0..n {
        let size = take(&mut bytes, 4)?;
        let len = u32::from_be_bytes([size[0], size[1], size[2], size[3]]);
        if len == u32::MAX {
            columns.push(None);
        } else {
            columns.push(Some(take(&mut bytes, len as usize)?.to_vec()));
        }
    }
    if !bytes.is_empty() {
        return Err(Error::Protocol);
    }
    Ok(columns)
}

fn read_message<R: Read>(stream: &mut R) -> Result<(u8, Vec<u8>), Error> {
    let mut head = [0; 5];
    stream
        .read_exact(&mut head)
        .map_err(|_| Error::Unavailable)?;
    let len = u32::from_be_bytes([head[1], head[2], head[3], head[4]]);
    let count = verified::payload_length(len, 65536).ok_or(Error::Protocol)?;
    let mut body = vec![0; count];
    stream
        .read_exact(&mut body)
        .map_err(|_| Error::Unavailable)?;
    Ok((head[0], body))
}

fn authenticate<R: Read>(stream: &mut R) -> Result<Option<[u8; 8]>, Error> {
    let (tag, body) = read_message(stream)?;
    if tag == b'E' {
        return Err(Error::Rejected);
    }
    if tag != b'R' || body.as_slice() != [0, 0, 0, 0] {
        return Err(Error::UnsupportedAuthentication);
    }
    let mut key = None;
    for _ in 0..64 {
        let (tag, body) = read_message(stream)?;
        match tag {
            b'E' => return Err(Error::Rejected),
            b'K' if key.is_none() && body.len() == 8 => {
                let mut bytes = [0; 8];
                bytes.copy_from_slice(&body);
                key = Some(bytes);
            }
            b'S' | b'N' => {}
            b'Z' if verified::ready_state(body.as_slice(), b'I') => return Ok(key),
            _ => return Err(Error::Protocol),
        }
    }
    Err(Error::Protocol)
}

#[derive(Clone, Copy)]
struct Cycle {
    success: u8,
    failure: u8,
    command: Option<&'static [u8]>,
}

const AUTOCOMMIT: Cycle = Cycle {
    success: b'I',
    failure: b'I',
    command: None,
};

#[derive(PartialEq, Eq)]
struct Reply {
    rows: Vec<Row>,
    tag: Vec<u8>,
}

enum Phase {
    DescribePlan,
    Close,
    Parse,
    Bind,
    Execute,
    Complete(Vec<u8>),
    Rejected(Error),
}

fn exchange<S: Read + Write>(
    stream: &mut S,
    request: &[u8],
    cycle: Cycle,
    max_rows: usize,
) -> Result<Reply, Error> {
    exchange_from(stream, request, cycle, max_rows, Phase::Parse)
}

fn exchange_from<S: Read + Write>(
    stream: &mut S,
    request: &[u8],
    cycle: Cycle,
    max_rows: usize,
    phase: Phase,
) -> Result<Reply, Error> {
    stream.write_all(request).map_err(|_| Error::Unavailable)?;
    receive_from(stream, cycle, max_rows, phase)
}

#[cfg(test)]
fn receive<R: Read>(stream: &mut R, cycle: Cycle, max_rows: usize) -> Result<Reply, Error> {
    receive_from(stream, cycle, max_rows, Phase::Parse)
}

// SET LOCAL can report both the new value and its restoration at commit.
// Keep encoding changes and malformed ParameterStatus frames out of this path.
fn format_notification(body: &[u8]) -> bool {
    let value = body
        .strip_prefix(b"DateStyle\0")
        .or_else(|| body.strip_prefix(b"TimeZone\0"))
        .and_then(|v| v.strip_suffix(b"\0"));
    value.is_some_and(|v| !v.is_empty() && !v.contains(&0))
}

fn receive_from<R: Read>(
    stream: &mut R,
    cycle: Cycle,
    max_rows: usize,
    mut phase: Phase,
) -> Result<Reply, Error> {
    let mut rows = Vec::new();
    for _ in 0..(MAX_ROWS + 64) {
        let (tag, body) = read_message(stream)?;
        if tag == b'N' || (tag == b'S' && format_notification(&body)) {
            continue;
        }
        phase = match (phase, tag) {
            // One computed column named QUERY PLAN, type json (OID 114),
            // variable length, no type modifier, text format.
            (Phase::DescribePlan, b'T')
                if body.as_slice()
                    == b"\0\x01QUERY PLAN\0\0\0\0\0\0\0\0\0\0\x72\xff\xff\xff\xff\xff\xff\0\0" =>
            {
                Phase::Execute
            }
            (Phase::Close, b'3') if body.is_empty() => Phase::Parse,
            (Phase::Parse, b'1') if body.is_empty() => Phase::Bind,
            (Phase::Bind, b'2') if body.is_empty() => Phase::Execute,
            (Phase::Execute, b'D') => {
                if rows.len() == max_rows {
                    return Err(Error::TooManyRows);
                }
                rows.push(row(body.as_slice())?);
                Phase::Execute
            }
            (Phase::Execute, b'C') => completion(cycle, body)?,
            (
                Phase::DescribePlan | Phase::Close | Phase::Parse | Phase::Bind | Phase::Execute,
                b'E',
            ) => Phase::Rejected(server_error(body.as_slice())?),
            (Phase::Complete(_), b'E') if cycle.command.is_none() && cycle.success == b'I' => {
                // Sync can reject an implicit commit after CommandComplete.
                Phase::Rejected(server_error(body.as_slice())?)
            }
            (Phase::Complete(tag), b'Z')
                if verified::ready_state(body.as_slice(), cycle.success) =>
            {
                return Ok(Reply { rows, tag })
            }
            (Phase::Rejected(error), b'Z')
                if verified::ready_state(body.as_slice(), cycle.failure) =>
            {
                return Err(error);
            }
            _ => return Err(Error::Protocol),
        };
    }
    Err(Error::Protocol)
}

fn completion(cycle: Cycle, body: Vec<u8>) -> Result<Phase, Error> {
    if let Some(expected) = cycle.command {
        if body == expected {
            return Ok(Phase::Complete(body));
        }
        if expected == b"COMMIT\0" && body == b"ROLLBACK\0" {
            return Ok(Phase::Rejected(Error::TransactionAborted));
        }
    } else if body.len() > 1 && body.last() == Some(&0) && !body[..body.len() - 1].contains(&0) {
        return Ok(Phase::Complete(body));
    }
    Err(Error::Protocol)
}

fn server_error(mut body: &[u8]) -> Result<Error, Error> {
    let mut outcome = None;
    let mut names: [Option<&[u8]>; 3] = [None; 3];
    while let Some((&field, rest)) = body.split_first() {
        if field == 0 {
            if rest.is_empty() {
                let mut error = outcome.ok_or(Error::Protocol)?;
                if let (Error::Constraint(violation), [Some(schema), Some(table), Some(name)]) =
                    (&mut error, names)
                {
                    if [schema, table, name]
                        .iter()
                        .all(|n| !n.is_empty() && n.len() <= 63)
                    {
                        violation.identity = Some([schema.to_vec(), table.to_vec(), name.to_vec()]);
                    }
                }
                return Ok(error);
            }
            break;
        }
        let end = rest
            .iter()
            .position(|byte| *byte == 0)
            .ok_or(Error::Protocol)?;
        let slot = match field {
            b's' => Some(0),
            b't' => Some(1),
            b'n' => Some(2),
            _ => None,
        };
        if let Some(index) = slot {
            if names[index].replace(&rest[..end]).is_some() {
                return Err(Error::Protocol);
            }
        } else if field == b'C' {
            let code = &rest[..end];
            if outcome.is_some()
                || code.len() != 5
                || !code
                    .iter()
                    .all(|byte| byte.is_ascii_digit() || byte.is_ascii_uppercase())
            {
                return Err(Error::Protocol);
            }
            outcome = Some(match code {
                b"08007" | b"40003" => Error::UnknownOutcome,
                b"23505" => Error::Constraint(Violation::new(Constraint::Unique)),
                b"23503" => Error::Constraint(Violation::new(Constraint::ForeignKey)),
                b"23502" => Error::Constraint(Violation::new(Constraint::NotNull)),
                b"23514" => Error::Constraint(Violation::new(Constraint::Check)),
                b"23P01" => Error::Constraint(Violation::new(Constraint::Exclusion)),
                b"40001" => Error::SerializationFailure,
                b"40P01" => Error::Deadlock,
                b"55P03" => Error::LockNotAvailable,
                b"57014" => Error::QueryCanceled,
                _ => Error::Rejected,
            });
        }
        body = &rest[end + 1..];
    }
    Err(Error::Protocol)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_settings_and_oversized_values_without_io() {
        assert!(LocalRepo::new(0, "db", "user").is_err());
        assert!(LocalRepo::new(5432, "x\0y", "user").is_err());
        assert!(LocalRepo::new(5432, "db", "").is_err());
        assert!(prepare("SELECT $1", &[b"bad\0value"]).is_err());
        assert!(prepare("SELECT $1", &[&vec![b'x'; 8193]]).is_err());
        assert!(prepare("SELECT $1", &[&vec![b'x'; 8192]]).is_ok());
    }

    #[test]
    fn generic_explain_keeps_placeholders_and_requires_one_json_result() {
        let packet = plan_request("SELECT $1::text LIMIT $2").unwrap();
        assert_eq!(packet[0], b'Q');
        assert_eq!(&packet[1..5], &((packet.len() - 1) as u32).to_be_bytes());
        assert_eq!(
            &packet[5..],
            b"EXPLAIN (GENERIC_PLAN, FORMAT JSON) SELECT $1::text LIMIT $2\0"
        );
        for sql in [
            "DELETE FROM t",
            "SELECT 1; SELECT 2",
            "SELECT \0",
            &format!("SELECT {}", "a".repeat(8180)),
        ] {
            assert_eq!(plan_request(sql), Err(Error::InvalidInput));
        }
        let mut wire = vec![b'T'];
        message(
            &mut wire,
            b"\0\x01QUERY PLAN\0\0\0\0\0\0\0\0\0\0\x72\xff\xff\xff\xff\xff\xff\0\0",
        );
        let description = wire.clone();
        wire.extend_from_slice(b"D\0\0\0\x0c\0\x01\0\0\0\x02[]");
        let done = b"C\0\0\0\x0cEXPLAIN\0Z\0\0\0\x05T";
        let response = [wire.as_slice(), done].concat();
        assert_eq!(plan_response(&mut response.as_slice()), Ok(b"[]".to_vec()));
        for invalid in [
            [description.as_slice(), done].concat(),
            [wire.as_slice(), b"C\0\0\0\x0dSELECT 1\0Z\0\0\0\x05T"].concat(),
            [response[..response.len() - 1].as_ref(), b"I"].concat(),
        ] {
            assert_eq!(plan_response(&mut invalid.as_slice()), Err(Error::Protocol));
        }
        let rejected = b"E\0\0\0\x0cC42601\0\0Z\0\0\0\x05E";
        assert_eq!(
            plan_response(&mut rejected.as_slice()),
            Err(Error::Rejected)
        );
    }

    #[test]
    fn binds_text_separately_from_sql() {
        let wire = prepare("SELECT $1", &[b"a'b"]).unwrap();
        assert!(wire.as_slice() == b"P\0\0\0\x11\0SELECT $1\0\0\0B\0\0\0\x13\0\0\0\0\0\x01\0\0\0\x03a'b\0\0E\0\0\0\x09\0\0\0\0\0S\0\0\0\x04");
    }

    #[test]
    fn a_null_is_distinct_from_an_empty_value() {
        let columns = row(b"\0\x02\xff\xff\xff\xff\0\0\0\0").unwrap();
        assert!(columns.len() == 2 && columns[0].is_none());
        assert!(columns[1].as_ref().unwrap().is_empty());
        assert!(row(b"\0\x01\0\0\0\x02a").is_err());
        assert!(row(b"\0\x00garbage").is_err());
        assert!(row(b"\0A").is_err());
    }

    #[test]
    fn message_length_excludes_only_the_tag() {
        assert!(verified::payload_length(3, 8).is_none());
        assert!(verified::payload_length(4, 0) == Some(0));
        assert!(verified::payload_length(12, 8) == Some(8));
        assert!(verified::payload_length(13, 8).is_none());
        assert!(verified::payload_length(u32::MAX, 65536).is_none());
    }

    #[test]
    fn refuses_challenges_incomplete_queries_and_extra_rows() {
        let mut challenge = &b"R\0\0\0\x08\0\0\0\x03"[..];
        assert!(authenticate(&mut challenge) == Err(Error::UnsupportedAuthentication));
        let mut error = &b"E\0\0\0\x04"[..];
        assert!(receive(&mut error, AUTOCOMMIT, 1) == Err(Error::Protocol));
        let mut early = &b"Z\0\0\0\x05I"[..];
        assert!(receive(&mut early, AUTOCOMMIT, 1) == Err(Error::Protocol));
        let mut extra = &b"1\0\0\0\x042\0\0\0\x04D\0\0\0\x06\0\0D\0\0\0\x06\0\0"[..];
        assert!(receive(&mut extra, AUTOCOMMIT, 1) == Err(Error::TooManyRows));
        let mut missing_ready = &b"1\0\0\0\x042\0\0\0\x04C\0\0\0\x0dSELECT 0\0"[..];
        assert!(receive(&mut missing_ready, AUTOCOMMIT, 1) == Err(Error::Unavailable));
    }
    // Construct bounded server packets using the wire length encoder.
    fn backend(out: &mut Vec<u8>, tag: u8, body: &[u8]) {
        out.push(tag);
        message(out, body);
    }

    #[cfg(unix)]
    #[test]
    fn proxy_requires_an_absolute_socket_path_and_valid_login() {
        for path in ["", "app.sock", "/tmp/name\0.sock", "/"] {
            assert!(matches!(
                LocalRepo::via_mtls_proxy(path, "pack", "reader"),
                Err(Error::InvalidInput)
            ));
        }
        for (database, user) in [("", "reader"), ("pack", "bad user")] {
            assert!(matches!(
                LocalRepo::via_mtls_proxy("/run/pack/app.sock", database, user),
                Err(Error::InvalidInput)
            ));
        }
    }

    #[test]
    fn startup_accepts_at_most_one_protocol_3_0_backend_key() {
        let startup = |keys: &[&[u8]]| {
            let mut wire = Vec::new();
            backend(&mut wire, b'R', &[0; 4]);
            for key in keys {
                backend(&mut wire, b'K', key);
            }
            backend(&mut wire, b'Z', b"I");
            authenticate(&mut wire.as_slice())
        };
        let key = b"12345678";
        assert_eq!(startup(&[]), Ok(None));
        assert_eq!(startup(&[key]), Ok(Some(*key)));
        assert_eq!(startup(&[key, key]), Err(Error::Protocol));
        assert_eq!(startup(&[b"short"]), Err(Error::Protocol));
        assert_eq!(startup(&[b"too long!"]), Err(Error::Protocol));
    }

    pub(super) fn command(rows: &[&[u8]], complete: &[u8], ready: &[u8]) -> Vec<u8> {
        let mut wire = Vec::new();
        backend(&mut wire, b'1', b"");
        backend(&mut wire, b'2', b"");
        for &body in rows {
            backend(&mut wire, b'D', body);
        }
        backend(&mut wire, b'C', complete);
        backend(&mut wire, b'Z', ready);
        wire
    }

    #[test]
    fn concurrent_index_requires_matching_completion_and_idle_or_reports_uncertainty() {
        let confirm = |bytes: Vec<u8>| {
            index::confirmed(
                receive(&mut bytes.as_slice(), AUTOCOMMIT, 0),
                b"CREATE INDEX\0",
            )
        };
        assert_eq!(confirm(command(&[], b"CREATE INDEX\0", b"I")), Ok(()));
        for bytes in [
            command(&[], b"DROP INDEX\0", b"I"),
            command(&[], b"CREATE INDEX\0", b"T"),
            command(&[b"\0\0"], b"CREATE INDEX\0", b"I"),
            vec![],
        ] {
            assert_eq!(confirm(bytes), Err(Error::UnknownOutcome));
        }
        let mut canceled = Vec::new();
        backend(&mut canceled, b'E', b"C57014\0\0");
        backend(&mut canceled, b'Z', b"I");
        assert_eq!(confirm(canceled), Err(Error::QueryCanceled));
    }

    #[test]
    fn concurrent_index_rejects_invalid_commands_and_budgets_before_checkout() {
        let db = LocalRepo::new(1, "pack", "test").unwrap();
        let lock = [b"7".as_slice(), b"1".as_slice()];
        let sql = "CREATE INDEX CONCURRENTLY jobs_id ON public.jobs (id)";
        for timeout in [
            Duration::ZERO,
            Duration::from_nanos(1),
            Duration::from_millis(i32::MAX as u64 + 1),
        ] {
            assert_eq!(
                db.concurrent_index(sql, lock, timeout),
                Err(Error::InvalidInput)
            );
        }
        for invalid in [
            "CREATE INDEX jobs_id ON public.jobs (id)",
            "DROP INDEX CONCURRENTLY x; SELECT 1",
            "BEGIN",
        ] {
            assert_eq!(
                db.concurrent_index(invalid, lock, Duration::from_secs(1)),
                Err(Error::InvalidInput)
            );
        }
    }

    #[test]
    fn late_cancellation_preserves_confirmed_autocommit_and_retires_socket() {
        use std::net::TcpListener;
        use std::sync::mpsc::channel;
        use std::thread;

        let server = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let (send, tokens) = channel();
        let repo = LocalRepo::new(server.local_addr().unwrap().port(), "pack", "fixture")
            .unwrap()
            .with_pool(1, Duration::ZERO)
            .unwrap()
            .with_cancel_listener(move |token| assert!(send.send(token).is_ok()));
        let client = repo.clone();
        let write = thread::spawn(move || {
            client.query_one("UPDATE jobs SET worker_id = 1 RETURNING id", &[])
        });

        // Bound both waits if a regression prevents one of the connections.
        let (accepted, peers) = channel();
        let accepts = thread::spawn(move || {
            for _ in 0..2 {
                let (stream, _) = server.accept().unwrap();
                stream.set_read_timeout(Some(io_timeout())).unwrap();
                accepted.send(stream).unwrap();
            }
        });
        let mut original = peers.recv_timeout(io_timeout()).unwrap();
        let mut length = [0; 4];
        original.read_exact(&mut length).unwrap();
        let size = u32::from_be_bytes(length) as usize;
        assert!((8..=256).contains(&size));
        original.read_exact(&mut vec![0; size - 4]).unwrap();
        let mut startup = Vec::new();
        backend(&mut startup, b'R', &[0; 4]);
        backend(&mut startup, b'K', b"12345678");
        backend(&mut startup, b'Z', b"I");
        original.write_all(&startup).unwrap();
        for tag in b"PBES" {
            assert_eq!(read_message(&mut original).unwrap().0, *tag);
        }
        let token = tokens.recv_timeout(io_timeout()).unwrap();
        let cancel = thread::spawn(move || token.cancel_query());
        let mut side = peers.recv_timeout(io_timeout()).unwrap();
        accepts.join().unwrap();
        side.read_exact(&mut [0; 16]).unwrap();
        drop(side);
        assert_eq!(cancel.join().unwrap(), Ok(true));
        // Only now deliver confirmation of a write that already committed.
        original
            .write_all(&command(&[b"\0\x01\0\0\0\x017"], b"UPDATE 1\0", b"I"))
            .unwrap();
        assert_eq!(original.read(&mut [0]).unwrap(), 0);
        assert_eq!(write.join().unwrap(), Ok(Some(vec![Some(b"7".to_vec())])));
        assert_eq!(repo.pool_stats().unwrap().idle, 0);
    }

    #[test]
    fn preserves_row_order_and_distinguishes_result_limits() {
        let first = b"\0\x01\0\0\0\x01a";
        let second = b"\0\x01\xff\xff\xff\xff";
        let wire = command(&[first, second], b"SELECT 2\0", b"I");
        let rows = receive(&mut wire.as_slice(), AUTOCOMMIT, 2).unwrap().rows;
        assert!(rows.len() == 2);
        assert!(rows[0][0].as_ref().unwrap().as_slice() == b"a");
        assert!(rows[1][0].is_none());
        assert!(receive(&mut wire.as_slice(), AUTOCOMMIT, 1) == Err(Error::TooManyRows));
        assert!(receive(&mut wire.as_slice(), AUTOCOMMIT, 0) == Err(Error::TooManyRows));
        let wire = command(&[], b"UPDATE 0\0", b"I");
        assert!(receive(&mut wire.as_slice(), AUTOCOMMIT, 0)
            .unwrap()
            .rows
            .is_empty());
        assert!(query_request("SELECT 1", &[], MAX_ROWS + 1) == Err(Error::InvalidInput));
    }

    #[test]
    fn session_format_notifications_preserve_the_response_phase() {
        let mut wire = Vec::new();
        backend(&mut wire, b'1', b"");
        backend(&mut wire, b'2', b"");
        backend(&mut wire, b'S', b"TimeZone\0UTC\0");
        backend(&mut wire, b'C', b"SELECT 0\0");
        backend(&mut wire, b'S', b"DateStyle\0ISO, YMD\0");
        backend(&mut wire, b'Z', b"I");
        assert!(receive(&mut wire.as_slice(), AUTOCOMMIT, 0).is_ok());
        for invalid in [
            b"TimeZone\0UTC".as_slice(),
            b"TimeZone\0\0",
            b"DateStyle\0ISO\0extra\0",
            b"client_encoding\0LATIN1\0",
        ] {
            let mut wire = Vec::new();
            backend(&mut wire, b'S', invalid);
            wire.extend(command(&[], b"SELECT 0\0", b"I"));
            assert!(receive(&mut wire.as_slice(), AUTOCOMMIT, 0) == Err(Error::Protocol));
        }
    }

    #[test]
    fn requires_valid_single_ready_byte_and_completion() {
        let ready = [b"I\0".as_slice(), b"T", b"E", b""];
        for body in ready {
            let wire = command(&[], b"SELECT 0\0", body);
            assert!(receive(&mut wire.as_slice(), AUTOCOMMIT, 0) == Err(Error::Protocol));
        }
        let wire = command(&[], b"SELECT\0trailing\0", b"I");
        assert!(receive(&mut wire.as_slice(), AUTOCOMMIT, 0) == Err(Error::Protocol));
    }

    #[test]
    fn backend_error_requires_matching_ready_and_well_formed_sqlstate() {
        let mut error = Vec::new();
        backend(&mut error, b'E', b"SERROR\0C23505\0Mduplicate\0\0");
        assert!(receive(&mut error.as_slice(), AUTOCOMMIT, 0) == Err(Error::Unavailable));
        backend(&mut error, b'Z', b"I");
        assert!(
            receive(&mut error.as_slice(), AUTOCOMMIT, 0)
                == Err(Error::Constraint(Violation::new(Constraint::Unique)))
        );

        let mut bad = Vec::new();
        backend(&mut bad, b'E', b"C23505\0C23505\0\0");
        backend(&mut bad, b'Z', b"I");
        assert!(receive(&mut bad.as_slice(), AUTOCOMMIT, 0) == Err(Error::Protocol));

        let mut unknown = Vec::new();
        backend(&mut unknown, b'E', b"C08007\0\0");
        backend(&mut unknown, b'Z', b"I");
        assert!(receive(&mut unknown.as_slice(), AUTOCOMMIT, 0) == Err(Error::UnknownOutcome));
    }
}

#[cfg(test)]
mod parameter_tests {
    use super::*;

    #[test]
    fn nullable_bind_and_read_guards() {
        let bytes = prepare_nullable("SELECT $1,$2", &[None, Some(b"")]).unwrap();
        assert!(bytes
            .windows(10)
            .any(|x| x == b"\0\x02\xff\xff\xff\xff\0\0\0\0"));
        let repo = LocalRepo::new(5432, "pack", "pack_app").unwrap();
        for sql in ["DELETE FROM t", "SELECT 1; COMMIT", "SELECT \0"] {
            assert!(repo.select(sql, &[], 1) == Err(Error::InvalidInput));
        }
        assert!(repo.query_nullable("SELECT 1", &[None; 17], 1) == Err(Error::InvalidInput));
    }

    #[test]
    fn diagnostics_are_exact_bounded_and_redacted() {
        let error = server_error(
            b"nsecret_key\0Mprivate body\0tsecret_table\0C23505\0Dprivate value\0ssecret_schema\0\0",
        ).unwrap();
        assert_eq!(format!("{error:?}"), "Constraint(Unique)");
        let Error::Constraint(v) = error else {
            panic!()
        };
        assert!(v.matches("secret_schema", "secret_table", "secret_key"));
        assert!(!v.matches("other", "secret_table", "secret_key"));
        assert!(!v.matches("secret_schema", "other", "secret_key"));
        assert!(!v.matches("secret_schema", "secret_table", "key"));

        for field in *b"stn" {
            let mut duplicate = b"C23505\0sdb\0ttbl\0nkey\0".to_vec();
            duplicate.extend_from_slice(&[field, b'x', 0, 0]);
            assert_eq!(server_error(&duplicate), Err(Error::Protocol));
        }
        let mut long = b"C23514\0sdb\0ttbl\0n".to_vec();
        long.extend_from_slice(&[b'x'; 64]);
        long.extend_from_slice(&[0, 0]);
        for partial in [
            long.as_slice(),
            b"C23514\0ttbl\0nkey\0\0",
            b"C23514\0sdb\0ttbl\0n\0\0",
        ] {
            assert_eq!(
                server_error(partial),
                Ok(Error::Constraint(Violation::new(Constraint::Check)))
            );
        }
    }

    #[test]
    fn sqlstate_only_no_message_text() {
        assert!(
            server_error(b"Mprivate data\0C23503\0\0")
                == Ok(Error::Constraint(Violation::new(Constraint::ForeignKey)))
        );
        assert!(server_error(b"C40P01\0\0") == Ok(Error::Deadlock));
        assert!(server_error(b"C42601\0\0") == Ok(Error::Rejected));
    }
}
