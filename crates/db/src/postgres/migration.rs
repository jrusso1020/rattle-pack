//! PostgreSQL implementation of the shared migration protocol.
use super::{Error, PgTransaction};
use pack_model::migration::{Applied, MigrationSession, ReversibleMigrationSession};
use pack_model::{Migration, Row};
use pack_pg_wire::MAX_ROWS;

// Both transactional migrations and standalone concurrent indexes use this pair.
pub(super) const MIGRATION_LOCK: [&[u8]; 2] = [b"724001", b"1"];

const LEDGER: &str = "CREATE TABLE IF NOT EXISTS public.pack_migrations (
    version integer PRIMARY KEY CHECK (version > 0),
    filename text NOT NULL,
    body text NOT NULL
)";

// Parse accepts a single statement. Let PostgreSQL parse a whole bound script,
// including semicolons in literals and function bodies. The function lives
// only for this privileged connection. It runs with the caller's privileges.
const EXECUTOR: &str = "CREATE FUNCTION pg_temp.pack_apply(script text)
    RETURNS void LANGUAGE plpgsql AS $$ BEGIN EXECUTE script; END $$";

impl MigrationSession for PgTransaction {
    fn lock_migrations(&mut self) -> Result<(), Error> {
        self.set_lock_timeout(std::time::Duration::from_secs(2))?;
        self.0.query_one(
            "SELECT pg_catalog.pg_advisory_xact_lock($1::integer, $2::integer)",
            &MIGRATION_LOCK,
        )?;
        Ok(())
    }

    fn history_after(&mut self, version: usize) -> Result<Vec<Applied>, Error> {
        if version == 0 {
            let exists = self
                .0
                .query_one(
                    "SELECT to_regclass('public.pack_migrations') IS NOT NULL",
                    &[],
                )?
                .ok_or(Error::Protocol)?;
            let row = Row::new(&exists, 1).map_err(|_| Error::Protocol)?;
            if !row.boolean(0).map_err(|_| Error::Protocol)? {
                return Ok(Vec::new());
            }
        }
        let rows = self.0.query_many(
            "SELECT version, filename, body FROM public.pack_migrations
             WHERE version > $1 ORDER BY version LIMIT $2",
            &[
                version.to_string().as_bytes(),
                MAX_ROWS.to_string().as_bytes(),
            ],
            MAX_ROWS,
        )?;
        let mut history = Vec::new();
        for fields in rows {
            let row = Row::new(&fields, 3).map_err(|_| Error::Protocol)?;
            let version = row.id(0).map_err(|_| Error::Protocol)?.get() as usize;
            history.push(Applied {
                version,
                name: row.required(1).map_err(|_| Error::Protocol)?.to_vec(),
                sql: row.required(2).map_err(|_| Error::Protocol)?.to_vec(),
            });
        }
        Ok(history)
    }

    fn prepare_migrations(&mut self) -> Result<(), Error> {
        self.0.create(LEDGER)?;
        self.0.create(EXECUTOR)
    }

    fn install(&mut self, change: &Migration) -> Result<(), Error> {
        self.apply_migration(
            change,
            change.sql(),
            "INSERT INTO public.pack_migrations (version, filename, body)
             VALUES ($1, $2, $3) RETURNING version",
        )
    }
}

impl ReversibleMigrationSession for PgTransaction {
    fn revert(&mut self, change: &Migration) -> Result<(), Error> {
        self.apply_migration(
            change,
            change.down_sql().ok_or(Error::InvalidInput)?,
            "DELETE FROM public.pack_migrations WHERE version = $1
             AND filename = $2 AND body = $3 RETURNING version",
        )
    }
}

impl PgTransaction {
    fn apply_migration(
        &mut self,
        change: &Migration,
        script: &str,
        record: &'static str,
    ) -> Result<(), Error> {
        self.0
            .query_one("SELECT pg_temp.pack_apply($1)", &[script.as_bytes()])?
            .ok_or(Error::Protocol)?;
        let version = change.version.to_string();
        let row = self
            .0
            .query_one(
                record,
                &[
                    version.as_bytes(),
                    change.name.as_bytes(),
                    change.sql().as_bytes(),
                ],
            )?
            .ok_or(Error::Protocol)?;
        if row.len() != 1 || row[0].as_deref() != Some(version.as_bytes()) {
            return Err(Error::Protocol);
        }
        Ok(())
    }
}
