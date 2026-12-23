//! Worker-owned on-demand transaction leases, using only public pack_db APIs.
use crate::Shared;
use pack_db::postgres::{Error, PgTransaction};
use pack_db::{Database, Postgres, RawRows, Session, TransactionError};
use std::sync::Arc;
use std::time::Duration;

pub enum Operation {
    Rejected,
    Busy,
    Db,
    StockEmpty,
    Shape,
}
impl From<Error> for Operation {
    fn from(error: Error) -> Self {
        match error {
            Error::Constraint(_) => Self::Rejected,
            Error::LockNotAvailable => Self::Busy,
            _ => Self::Db,
        }
    }
}
pub type Failure = TransactionError<Operation, Error>;

pub struct Lease {
    tx: Option<PgTransaction>,
    shared: Arc<Shared>,
}
impl Lease {
    fn new(tx: PgTransaction, shared: Arc<Shared>) -> Self {
        {
            let mut counts = shared.counts.lock().unwrap();
            counts.active += 1;
            counts.peak = counts.peak.max(counts.active);
        }
        Self {
            tx: Some(tx),
            shared,
        }
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        // Close unfinished work before recording release, including on context drop.
        self.tx.take();
        self.shared.counts.lock().unwrap().active -= 1;
    }
}

pub struct Store {
    repo: Postgres<'static>,
    lease: Option<Lease>,
    shared: Arc<Shared>,
}
impl Store {
    pub fn new(port: u16, shared: Arc<Shared>) -> Self {
        Self {
            repo: Postgres::new(port, "pack", "stock_service_app").unwrap(),
            lease: None,
            shared,
        }
    }
    // Same consume-on-finish policy as Database::transaction, kept explicit here
    // so the context owns the actual socket through commit/rollback and cleanup.
    fn run<T>(
        &mut self,
        op: impl FnOnce(&mut PgTransaction) -> Result<T, Operation>,
    ) -> Result<T, Failure> {
        if self.lease.is_some() {
            return Err(TransactionError::Begin(Error::InvalidInput));
        }
        let tx = self.repo.begin().map_err(TransactionError::Begin)?;
        self.lease = Some(Lease::new(tx, self.shared.clone()));
        let result = op(self.lease.as_mut().unwrap().tx.as_mut().unwrap());
        let mut lease = self.lease.take().unwrap();
        let tx = lease.tx.take().unwrap();
        let finished = match result {
            Ok(value) => tx.commit().map(|_| value).map_err(TransactionError::Commit),
            Err(operation) => match tx.rollback() {
                Ok(()) => Err(TransactionError::Operation(operation)),
                Err(rollback) => Err(TransactionError::Rollback {
                    operation,
                    rollback,
                }),
            },
        };
        drop(lease);
        finished
    }
    pub fn ready(&mut self) -> Result<(), Failure> {
        self.run(|tx| {
            number(
                &tx.query(
                    "SELECT available FROM public.stock_service_stock WHERE id = 1",
                    &[],
                    1,
                )?,
                0,
                0,
            )?;
            tx.query(
                "SELECT id FROM public.stock_service_reservations LIMIT 1",
                &[],
                1,
            )?;
            tx.query(
                "SELECT reservation_id FROM public.stock_service_audit LIMIT 1",
                &[],
                1,
            )?;
            Ok(())
        })
    }
    pub fn inventory(&mut self) -> Result<i64, Failure> {
        self.run(|tx| {
            number(
                &tx.query(
                    "SELECT available FROM public.stock_service_stock WHERE id = 1",
                    &[],
                    1,
                )?,
                0,
                0,
            )
        })
    }
    pub fn reservations(&mut self) -> Result<Vec<(i64, i64)>, Failure> {
        self.run(|tx| {
            let rows = tx.query(
                "SELECT id, units FROM public.stock_service_reservations ORDER BY id DESC LIMIT 5",
                &[],
                5,
            )?;
            let mut output = Vec::new();
            for index in 0..rows.len() {
                output.push((number(&rows, index, 0)?, number(&rows, index, 1)?));
            }
            Ok(output)
        })
    }
    pub fn reserve(&mut self, units: i64) -> Result<(i64, i64), Failure> {
        self.run(|tx| {
            tx.set_lock_timeout(Duration::from_millis(2000))?;
            let value = units.to_string();
            let rows = tx.query("UPDATE public.stock_service_stock SET available = available - $1::bigint WHERE id = 1 AND available >= $1::bigint RETURNING available", &[value.as_bytes()], 1)?;
            if rows.is_empty() { return Err(Operation::StockEmpty); }
            let remaining = number(&rows, 0, 0)?;
            let saved = tx.query("INSERT INTO public.stock_service_reservations (units) VALUES ($1::bigint) RETURNING id", &[value.as_bytes()], 1)?;
            let id = number(&saved, 0, 0)?;
            let key = id.to_string();
            tx.query("INSERT INTO public.stock_service_audit (reservation_id) VALUES ($1::bigint)", &[key.as_bytes()], 0)?;
            Ok((id, remaining))
        })
    }
}
impl Drop for Store {
    fn drop(&mut self) {
        self.lease.take();
        self.shared.counts.lock().unwrap().contexts_dropped += 1;
    }
}
fn number(rows: &RawRows, row: usize, column: usize) -> Result<i64, Operation> {
    let bytes = rows
        .get(row)
        .and_then(|r| r.get(column))
        .and_then(|v| v.as_deref())
        .ok_or(Operation::Shape)?;
    std::str::from_utf8(bytes)
        .ok()
        .and_then(|v| v.parse::<i64>().ok())
        .ok_or(Operation::Shape)
}
