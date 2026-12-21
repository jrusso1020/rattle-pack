//! Forward-only, explicitly ordered migrations. The database owns locking,
//! transactional execution and persistence. The application owns the manifest.
use super::database::{Database, Session, TransactionError};
use super::schema::{self, Change, SchemaDialect, SchemaError};
use super::verified;

/// A reviewed script embedded by the consumer. Versions start at one.
/// Identity includes the exact name and SQL, including whitespace.
#[derive(Clone)]
pub struct Migration {
    pub version: usize,
    pub name: &'static str,
    sql: String,
}

impl Migration {
    pub fn new(version: usize, name: &'static str, sql: &'static str) -> Self {
        Self {
            version,
            name,
            sql: sql.to_string(),
        }
    }

    /// Compile a version offline. The exact result is its durable identity.
    pub fn schema<D: SchemaDialect>(
        version: usize,
        name: &'static str,
        dialect: D,
        changes: &[Change],
    ) -> Result<Self, SchemaError> {
        let schema = schema::validate(changes)?;
        let sql = dialect.render(&schema)?;
        Ok(Self { version, name, sql })
    }

    /// Return the exact SQL compared with the installed version.
    pub fn sql(&self) -> &str {
        &self.sql
    }
}

/// One row of committed history, ordered by version.
pub struct Applied {
    pub version: usize,
    pub name: Vec<u8>,
    pub sql: Vec<u8>,
}

/// Optional capability of a transaction. The driver holds the lock until
/// commit or rollback. Each method must run on that same connection.
pub trait MigrationSession: Session {
    /// Serialize installers even when there is no history table yet.
    fn lock_migrations(&mut self) -> Result<(), Self::Error>;
    /// Return the next page strictly after this version. Empty means EOF.
    /// A missing ledger is empty. This method must not create it.
    fn history_after(&mut self, version: usize) -> Result<Vec<Applied>, Self::Error>;
    /// Bootstrap migration infrastructure only when there is work to do.
    fn prepare_migrations(&mut self) -> Result<(), Self::Error>;
    /// Apply the script and record it atomically inside the open transaction.
    fn install(&mut self, change: &Migration) -> Result<(), Self::Error>;
}

/// A public label without the SQL payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MigrationInfo {
    pub version: usize,
    pub name: &'static str,
}

/// Snapshot of a checked manifest at commit. Versions are contiguous from one.
#[derive(Debug, PartialEq, Eq)]
pub struct MigrationReport {
    previous: usize,
    current: usize,
    entries: Vec<MigrationInfo>,
}

impl MigrationReport {
    /// Last installed version, or zero on a fresh database.
    pub fn current(&self) -> usize {
        self.current
    }

    /// All installed versions in order, including earlier runs.
    pub fn installed(&self) -> &[MigrationInfo] {
        &self.entries[..self.current]
    }

    /// Only the versions installed by this call.
    pub fn applied(&self) -> &[MigrationInfo] {
        &self.entries[self.previous..self.current]
    }

    /// Versions that would run on the next unrestricted migration.
    pub fn pending(&self) -> &[MigrationInfo] {
        &self.entries[self.current..]
    }
}

/// No SQL bodies appear in these diagnostics. The outer transaction error
/// distinguishes begin, application, failed rollback and unconfirmed commit.
#[derive(Debug, PartialEq, Eq)]
pub enum MigrationError<E> {
    InvalidVersion { expected: usize, found: usize },
    InvalidName { version: usize },
    InvalidSql { version: usize },
    UnknownTarget { target: usize, latest: usize },
    Backward { current: usize, target: usize },
    Diverged { version: usize },
    Lock(E),
    History(E),
    Prepare(E),
    Install { version: usize, source: E },
}

pub type MigrationResult<E> = Result<MigrationReport, TransactionError<MigrationError<E>, E>>;

fn validate<E>(changes: &[Migration]) -> Result<(), MigrationError<E>> {
    for (index, change) in changes.iter().enumerate() {
        let version = index + 1;
        if change.version != version {
            return Err(MigrationError::InvalidVersion {
                expected: version,
                found: change.version,
            });
        }
        if change.name.trim().is_empty() || change.name.as_bytes().contains(&0) {
            return Err(MigrationError::InvalidName { version });
        }
        if change.sql.trim().is_empty() || change.sql.as_bytes().contains(&0) {
            return Err(MigrationError::InvalidSql { version });
        }
    }
    Ok(())
}

fn check_history<S: MigrationSession>(
    session: &mut S,
    changes: &[Migration],
) -> Result<usize, MigrationError<S::Error>> {
    let mut current = 0;
    loop {
        let page = session
            .history_after(current)
            .map_err(MigrationError::History)?;
        if page.is_empty() {
            return Ok(current);
        }
        for record in page {
            let change = changes.get(current).ok_or(MigrationError::Diverged {
                version: record.version,
            })?;
            if record.version != change.version
                || record.name != change.name.as_bytes()
                || record.sql != change.sql.as_bytes()
            {
                return Err(MigrationError::Diverged {
                    version: change.version,
                });
            }
            current += 1;
        }
    }
}

pub(super) fn run<D: Database + ?Sized>(
    db: &D,
    changes: &[Migration],
    target: Option<usize>,
) -> MigrationResult<D::Error>
where
    D::Tx: MigrationSession,
{
    validate(changes).map_err(TransactionError::Operation)?;
    let latest = changes.len();
    if let Some(target) = target {
        if target > latest {
            return Err(TransactionError::Operation(MigrationError::UnknownTarget {
                target,
                latest,
            }));
        }
    }
    db.transaction(|session| {
        session.lock_migrations().map_err(MigrationError::Lock)?;
        let previous = check_history(session, changes)?;
        let current = target.unwrap_or(previous);
        let count = verified::migration_count(previous, current, latest).ok_or(
            MigrationError::Backward {
                current: previous,
                target: current,
            },
        )?;
        if count > 0 {
            session
                .prepare_migrations()
                .map_err(MigrationError::Prepare)?;
            for change in changes.iter().skip(previous).take(count) {
                session
                    .install(change)
                    .map_err(|source| MigrationError::Install {
                        version: change.version,
                        source,
                    })?;
            }
        }
        let mut entries = Vec::with_capacity(latest);
        for change in changes {
            entries.push(MigrationInfo {
                version: change.version,
                name: change.name,
            });
        }
        Ok(MigrationReport {
            previous,
            current,
            entries,
        })
    })
}
