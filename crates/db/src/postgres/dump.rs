//! Hold a checked PostgreSQL snapshot open while a trusted host runs pg_dump.
//! The dump client must import the snapshot before this callback returns.
use super::{Error, Isolation, Postgres, TransactionIsolation};
use pack_model::database::TransactionError;
use pack_model::migration::{MigrationError, MigrationSession};
use pack_model::{Migration, Row};
use std::io::{self, Read, Write};

/// A short-lived source for a local structure export. Never log snapshot IDs.
pub struct DumpSource<'a> {
    pub snapshot: &'a str,
    pub database: &'a str,
    pub user: &'a str,
    pub port: u16,
    /// Installed prefix verified against the application's manifest.
    pub version: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum DumpError {
    /// The export protocol can only describe a loopback TCP connection.
    RequiresLoopback,
    History(Box<MigrationError<Error>>),
    Adapter(Box<Error>),
    InvalidSource,
    Client(io::ErrorKind),
}

impl Postgres<'_> {
    /// Check history and keep the migration lock until the consumer has finished
    /// using the exported snapshot. Publish the output only on confirmed success.
    /// A proxy client returns [DumpError::RequiresLoopback] before checkout.
    pub fn with_schema_dump(
        &self,
        changes: &[Migration],
        consume: impl FnOnce(&DumpSource<'_>) -> io::Result<()>,
    ) -> Result<(), TransactionError<DumpError, Error>> {
        // The host reconnects to 127.0.0.1. A server-side port cannot
        // identify the endpoint the application used to reach that server.
        let port = self
            .0
            .loopback_port()
            .ok_or(TransactionError::Operation(DumpError::RequiresLoopback))?;
        self.transaction_at(Isolation::ReadCommitted, |tx| {
            // The history read and export must see the preceding installer's commit
            // even if it was still running when we began waiting for the lock.
            let version = tx
                .migration_version(changes)
                .map_err(|e| DumpError::History(Box::new(e)))?;
            let fields = tx
                .0
                .query_one(
                    "SELECT pg_catalog.pg_export_snapshot(), pg_catalog.current_database(), SESSION_USER",
                    &[],
                )
                .map_err(|e| DumpError::Adapter(Box::new(e)))?
                .ok_or(DumpError::InvalidSource)?;
            let row = Row::new(&fields, 3).map_err(|_| DumpError::InvalidSource)?;
            let value = |i| std::str::from_utf8(row.required(i).ok()?).ok();
            let name = |i| {
                value(i).filter(|s| {
                    !s.is_empty()
                        && s.len() <= 63
                        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                })
            };
            let source = DumpSource {
                snapshot: value(0)
                    .filter(|s| {
                        !s.is_empty()
                            && s.len() <= 128
                            && s.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
                    })
                    .ok_or(DumpError::InvalidSource)?,
                database: name(1).ok_or(DumpError::InvalidSource)?,
                user: name(2).ok_or(DumpError::InvalidSource)?,
                port,
                version,
            };
            consume(&source).map_err(|e| DumpError::Client(e.kind()))
        })
    }

    /// Administrative entry point for the pack-db host tool. Use a dedicated
    /// pair of pipes. EOF or a negative acknowledgement aborts the export.
    pub fn export_schema(
        &self,
        changes: &[Migration],
    ) -> Result<(), TransactionError<DumpError, Error>> {
        self.with_schema_dump(changes, |source| {
            source.serve(&mut io::stdin(), &mut io::stdout())
        })
    }
}

impl DumpSource<'_> {
    fn serve(&self, input: &mut impl Read, output: &mut impl Write) -> io::Result<()> {
        writeln!(
            output,
            "pack-db-v1\t{}\t{}\t{}\t{}\t{}",
            self.port, self.database, self.user, self.version, self.snapshot
        )?;
        output.flush()?;
        let mut reply = [0; 3];
        input.read_exact(&mut reply)?;
        if &reply != b"OK\n" {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn proxy_export_is_rejected_before_checkout() {
        let db = Postgres::via_mtls_proxy("/dev/null/proxy.sock", "pack", "worker")
            .unwrap()
            .with_pool(1, std::time::Duration::ZERO)
            .unwrap();
        assert_eq!(
            db.with_schema_dump(&[], |_| panic!("unexpected snapshot")),
            Err(TransactionError::Operation(DumpError::RequiresLoopback))
        );
    }

    #[test]
    fn pipe_requires_acknowledgement_from_the_dump_client() {
        let source = DumpSource {
            snapshot: "00000003-0000001B-1",
            database: "catalog",
            user: "schema_owner",
            port: 5432,
            version: 3,
        };
        let mut bytes = Vec::new();
        source.serve(&mut &b"OK\n"[..], &mut bytes).unwrap();
        assert_eq!(
            bytes,
            b"pack-db-v1\t5432\tcatalog\tschema_owner\t3\t00000003-0000001B-1\n"
        );
        for input in [b"".as_slice(), b"OK", b"NO\n"] {
            assert!(source.serve(&mut &input[..], &mut Vec::new()).is_err());
        }
    }
}
