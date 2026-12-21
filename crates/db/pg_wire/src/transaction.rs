use std::io::{Read, Write};
use std::net::TcpStream;

use super::{exchange, prepare, query_request, synchronized, terminate, Cycle, Error, Row};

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

/// An explicit transaction on a dedicated connection.
///
/// Dropping this value closes the connection. PostgreSQL then rolls back an
/// open transaction. An attempted commit consumes the value.
pub struct Transaction {
    stream: Option<TcpStream>,
    failed: bool,
}

pub(super) fn select(
    mut stream: TcpStream,
    request: &[u8],
    limit: usize,
) -> Result<Vec<Row>, Error> {
    control(&mut stream, "BEGIN READ ONLY", BEGIN)?;
    let rows = exchange(&mut stream, request, QUERY, limit)?.rows;
    control(&mut stream, "ROLLBACK", ROLLBACK)?;
    terminate(&mut stream);
    Ok(rows)
}

impl Transaction {
    pub(super) fn begin(mut stream: TcpStream) -> Result<Self, Error> {
        control(&mut stream, "BEGIN", BEGIN)?;
        Ok(Self {
            stream: Some(stream),
            failed: false,
        })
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
        if self.failed {
            return Err(Error::TransactionAborted);
        }
        if !is_data_statement(sql) {
            return Err(Error::InvalidInput);
        }
        let request = query_request(sql, params, max_rows)?;
        self.run(&request, max_rows)
    }

    /// Execute one trusted, static CREATE statement inside this transaction.
    /// PostgreSQL's extended protocol rejects multiple statements at Parse.
    /// Kept separate from application queries and transaction control.
    pub fn create(&mut self, sql: &'static str) -> Result<(), Error> {
        if self.failed {
            return Err(Error::TransactionAborted);
        }
        if !sql.starts_with("CREATE ") {
            return Err(Error::InvalidInput);
        }
        let request = query_request(sql, &[], 0)?;
        self.run(&request, 0)?;
        Ok(())
    }

    /// Run a trusted renderer's SELECT on this session. The transaction can
    /// see its own writes. Never pass user input as SQL.
    pub fn select(
        &mut self,
        sql: &str,
        params: &[&[u8]],
        max_rows: usize,
    ) -> Result<Vec<Row>, Error> {
        if self.failed {
            return Err(Error::TransactionAborted);
        }
        let request = super::select_request(sql, params, max_rows)?;
        self.run(&request, max_rows)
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
        if self.failed {
            return Err(Error::TransactionAborted);
        }
        if remaining > super::MAX_ROWS {
            return Err(Error::InvalidInput);
        }
        let prefix = write_command(sql, true)?;
        self.run_with(&super::prepare_nullable(sql, params)?, remaining, |reply| {
            returned(reply, prefix)
        })
    }

    /// Execute a trusted generated write without RETURNING. Only report the
    /// server's count after the transaction state has been confirmed.
    pub fn write_count(&mut self, sql: &str, params: &[Option<&[u8]>]) -> Result<u64, Error> {
        if self.failed {
            return Err(Error::TransactionAborted);
        }
        let prefix = write_command(sql, false)?;
        self.run_with(&super::prepare_nullable(sql, params)?, 0, |reply| {
            affected(&reply.tag, prefix)
        })
    }

    /// Like query_many, with None for SQL NULL.
    pub fn query_nullable(
        &mut self,
        sql: &'static str,
        params: &[Option<&[u8]>],
        max_rows: usize,
    ) -> Result<Vec<Row>, Error> {
        if self.failed {
            return Err(Error::TransactionAborted);
        }
        if !is_data_statement(sql) || max_rows > super::MAX_ROWS {
            return Err(Error::InvalidInput);
        }
        self.run(&super::prepare_nullable(sql, params)?, max_rows)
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
        let stream = self.stream.as_mut().ok_or(Error::TransactionAborted)?;
        match exchange(stream, request, QUERY, max_rows).and_then(decode) {
            Ok(value) => Ok(value),
            Err(
                error @ (Error::Rejected
                | Error::Constraint(_)
                | Error::SerializationFailure
                | Error::Deadlock),
            ) => {
                self.failed = true;
                Err(error)
            }
            Err(error) => {
                self.stream = None;
                self.failed = true;
                Err(error)
            }
        }
    }

    /// Commit once. If the reply cannot confirm the outcome, return
    /// [Error::UnknownOutcome]. The transaction cannot be reused.
    pub fn commit(mut self) -> Result<(), Error> {
        if self.failed {
            return Err(Error::TransactionAborted);
        }
        let mut stream = self.stream.take().ok_or(Error::TransactionAborted)?;
        let result = commit_once(&mut stream);
        if synchronized(&result) {
            terminate(&mut stream);
        }
        result
    }

    /// Roll back the open transaction and close its connection.
    pub fn rollback(mut self) -> Result<(), Error> {
        let mut stream = self.stream.take().ok_or(Error::TransactionAborted)?;
        let result = control(&mut stream, "ROLLBACK", ROLLBACK);
        if synchronized(&result) {
            terminate(&mut stream);
        }
        result
    }
}

// These guards check the trusted renderer's shape, never arbitrary user SQL.
fn write_command(sql: &str, returning: bool) -> Result<&'static [u8], Error> {
    if sql.contains(';') || sql.contains(" RETURNING ") != returning {
        return Err(Error::InvalidInput);
    }
    if sql.starts_with("INSERT INTO ") {
        Ok(b"INSERT 0 ")
    } else if sql.starts_with("UPDATE ") && sql.contains(" WHERE ") {
        Ok(b"UPDATE ")
    } else if sql.starts_with("DELETE FROM ") && sql.contains(" WHERE ") {
        Ok(b"DELETE ")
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
            | Error::Deadlock),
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
    fn generated_deletes_require_scope_and_returning_before_io() {
        let mut tx = Transaction {
            stream: None,
            failed: false,
        };
        for sql in [
            "DELETE FROM items RETURNING id",
            "DELETE FROM items WHERE id = $1",
            "DELETE FROM items WHERE id = $1 RETURNING id;",
        ] {
            assert_eq!(tx.write_returning(sql, &[]), Err(Error::InvalidInput));
        }
        assert!(!tx.failed);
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
            stream: None,
            failed: false,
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
        assert!(!tx.failed);
    }

    #[test]
    fn bulk_counts_require_an_exact_tag_and_canonical_count() {
        let insert = write_command("INSERT INTO t (id) VALUES ($1)", false).unwrap();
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
        let update = write_command("UPDATE t SET x = $1 WHERE y = $2", false).unwrap();
        let delete = write_command("DELETE FROM t WHERE id = $1", false).unwrap();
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
