//! Explicitly ordered migrations. The database owns locking,
//! transactional execution and persistence. The application owns the manifest.
use super::database::{Database, Session, TransactionError};
use super::schema::{self, Change, SchemaDialect, SchemaError};
use super::verified;

/// Register reviewed sibling modules in execution order. Each module defines
/// `pub(super) fn migration() -> Result<Migration, SchemaError>`. The generated
/// `append_to` function extends an existing manifest or starts an empty one.
#[macro_export]
macro_rules! declare_migration_modules {
    ($($module:ident),* $(,)?) => {
        $(mod $module;)*
        pub fn append_to(changes: &mut Vec<$crate::Migration>) -> Result<(), $crate::schema::SchemaError> {
            let pending: Vec<$crate::Migration> = vec![$($module::migration()?),*];
            changes.extend(pending);
            Ok(())
        }
    };
}

/// A reviewed script embedded by the consumer. Versions start at one.
/// Identity includes the exact name and forward SQL, including whitespace.
/// An optional reverse script belongs to the current trusted manifest.
#[derive(Clone)]
pub struct Migration {
    pub version: usize,
    pub name: &'static str,
    sql: String,
    down: Option<String>,
}

impl Migration {
    pub fn new(version: usize, name: &'static str, sql: &'static str) -> Self {
        Self {
            version,
            name,
            sql: sql.to_string(),
            down: None,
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
        Ok(Self {
            version,
            name,
            sql,
            down: None,
        })
    }

    /// Attach a reviewed, transactional reverse script to this version.
    pub fn with_down(mut self, sql: &'static str) -> Self {
        self.down = Some(sql.to_string());
        self
    }

    /// Validate and render each direction independently with the same dialect.
    /// Supply the reverse operations in their intended execution order.
    pub fn reversible_schema<D: SchemaDialect>(
        version: usize,
        name: &'static str,
        dialect: D,
        up: &[Change],
        down: &[Change],
    ) -> Result<Self, SchemaError> {
        let sql = dialect.render(&schema::validate(up)?)?;
        let down = dialect.render(&schema::validate(down)?)?;
        Ok(Self {
            version,
            name,
            sql,
            down: Some(down),
        })
    }

    /// The reverse script supplied by this application, if present.
    pub fn down_sql(&self) -> Option<&str> {
        self.down.as_deref()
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
    /// Verify the installed prefix while holding the migration lock for
    /// the remainder of this transaction. Does not prepare or install DDL.
    fn migration_version(
        &mut self,
        changes: &[Migration],
    ) -> Result<usize, MigrationError<Self::Error>>
    where
        Self: Sized,
    {
        validate(changes)?;
        lock_and_check(self, changes)
    }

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

/// Optional driver support for reversing an installed migration.
pub trait ReversibleMigrationSession: MigrationSession {
    /// Execute the supplied inverse and remove only the matching history row.
    /// Both operations must use the same locked transaction as installation.
    fn revert(&mut self, change: &Migration) -> Result<(), Self::Error>;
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
        &self.entries[self.previous.min(self.current)..self.current]
    }

    /// Versions removed by this call, in manifest order (oldest first).
    pub fn reverted(&self) -> &[MigrationInfo] {
        &self.entries[self.current..self.previous.max(self.current)]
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
    InvalidDownSql { version: usize },
    Irreversible { version: usize },
    Forward { current: usize, target: usize },
    UnknownTarget { target: usize, latest: usize },
    Backward { current: usize, target: usize },
    Diverged { version: usize },
    UnexpectedVersion { expected: usize, current: usize },
    Lock(E),
    History(E),
    Prepare(E),
    Install { version: usize, source: E },
    Revert { version: usize, source: E },
}

pub type MigrationResult<E> = Result<MigrationReport, TransactionError<MigrationError<E>, E>>;

/// Check version order, names and script bodies offline using the same
/// preflight as the installer. This cannot check installed history or execute SQL.
pub fn validate_manifest(changes: &[Migration]) -> Result<(), MigrationError<()>> {
    validate(changes)
}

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
        if let Some(sql) = change.down_sql() {
            if sql.trim().is_empty() || sql.as_bytes().contains(&0) {
                return Err(MigrationError::InvalidDownSql { version });
            }
        }
    }
    Ok(())
}

fn lock_and_check<S: MigrationSession>(
    session: &mut S,
    changes: &[Migration],
) -> Result<usize, MigrationError<S::Error>> {
    session.lock_migrations().map_err(MigrationError::Lock)?;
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

pub(super) enum Target {
    Status,
    Version(usize),
    Steps {
        from: usize,
        count: std::num::NonZeroUsize,
    },
}

pub(super) fn run<D: Database + ?Sized>(
    db: &D,
    changes: &[Migration],
    target: Target,
) -> MigrationResult<D::Error>
where
    D::Tx: MigrationSession,
{
    with_history(db, changes, target, |session, previous, current| {
        let count = verified::migration_count(previous, current, changes.len()).ok_or(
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
        Ok(())
    })
}

pub(super) fn revert<D: Database + ?Sized>(
    db: &D,
    changes: &[Migration],
    target: usize,
) -> MigrationResult<D::Error>
where
    D::Tx: ReversibleMigrationSession,
{
    let target = Target::Version(target);
    with_history(db, changes, target, |session, previous, current| {
        // The same interval as an upgrade, walked in reverse.
        let count = verified::migration_count(current, previous, changes.len()).ok_or(
            MigrationError::Forward {
                current: previous,
                target: current,
            },
        )?;
        if count == 0 {
            return Ok(());
        }
        let steps = &changes[current..previous];
        for change in steps.iter().rev() {
            if change.down_sql().is_none() {
                return Err(MigrationError::Irreversible {
                    version: change.version,
                });
            }
        }
        session
            .prepare_migrations()
            .map_err(MigrationError::Prepare)?;
        for change in steps.iter().rev() {
            session
                .revert(change)
                .map_err(|source| MigrationError::Revert {
                    version: change.version,
                    source,
                })?;
        }
        Ok(())
    })
}

fn with_history<D: Database + ?Sized>(
    db: &D,
    changes: &[Migration],
    target: Target,
    execute: impl FnOnce(&mut D::Tx, usize, usize) -> Result<(), MigrationError<D::Error>>,
) -> MigrationResult<D::Error>
where
    D::Tx: MigrationSession,
{
    validate(changes).map_err(TransactionError::Operation)?;
    let latest = changes.len();
    if let Target::Version(target) = target {
        if target > latest {
            return Err(TransactionError::Operation(MigrationError::UnknownTarget {
                target,
                latest,
            }));
        }
    }
    db.transaction(|session| {
        let previous = lock_and_check(session, changes)?;
        let current = match target {
            Target::Status => previous,
            Target::Version(version) => version,
            Target::Steps { from, count } => {
                // A second worker must not consume the next batch after waiting
                // for the first worker to commit and release the lock.
                if from != previous {
                    return Err(MigrationError::UnexpectedVersion {
                        expected: from,
                        current: previous,
                    });
                }
                previous.saturating_add(count.get()).min(latest)
            }
        };
        execute(session, previous, current)?;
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
