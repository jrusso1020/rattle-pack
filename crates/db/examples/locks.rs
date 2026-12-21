//! Run scripts/showcase locks against an empty disposable PostgreSQL database.
use pack_db::postgres::{Error, PgTransaction};
use pack_db::schema::{BigInt, Change, Column, Kind, Table};
use pack_db::{
    model, BuildError, Database, FetchError, Id, LockingSession, Migration, Order, PageLimit,
    Postgres, PostgresSchema, RowLock, SavepointError, SavepointSession, Select, Session,
    WriteError, WriteSession,
};
use std::time::{Duration, Instant};

model! {
    pub struct Job("jobs") {
        pub id: Id,
        pub queue: Id => "queue_id",
        pub worker: Option<Id> => "worker_id",
    }
}

fn pending(queue: Id) -> Result<Select<Job>, BuildError> {
    let mut jobs = Job::select(PageLimit::new(8).unwrap())?;
    jobs.eq(&Job::queue()?, &queue)?
        .is_null(&Job::worker()?)?
        .order_by(&Job::id()?, Order::Asc)?;
    Ok(jobs)
}

// Keep the transaction short. Start processing only after it commits.
fn claim(tx: &mut PgTransaction, queue: Id, worker: Id) -> Result<Option<Job>, WriteError<Error>> {
    let Some(job) = tx
        .lock_first(pending(queue)?, RowLock::for_update().skip_locked())
        .map_err(WriteError::Lookup)?
    else {
        return Ok(None);
    };
    assign(tx, job, worker)
}

fn assign(tx: &mut PgTransaction, job: Job, worker: Id) -> Result<Option<Job>, WriteError<Error>> {
    let assign = Job::update(Job::id()?, &job.id)?
        .filter(Job::queue()?, &job.queue)?
        .set(Job::worker()?, &worker)?;
    tx.update(assign)
}

fn install(db: &Postgres<'_>) -> Result<(), BuildError> {
    let jobs = Table::new("jobs")
        .add("id", Kind::Identity)
        .add("queue_id", BigInt::new().positive())
        .column(Column::new("worker_id", BigInt::new().positive()).nullable());
    let schema =
        Migration::schema(1, "queue", PostgresSchema, &[Change::CreateTable(jobs)]).unwrap();
    db.migrate(&[schema]).unwrap();
    // The first job belongs to a different queue.
    for q in [9, 1, 1] {
        let job = Job::insert()?.set(Job::queue()?, &Id::new(q).unwrap())?;
        db.insert(job).unwrap().unwrap();
    }
    Ok(())
}

fn compatibility(db: &Postgres<'_>, queue: Id) {
    let strengths = [
        RowLock::for_key_share(),
        RowLock::for_share(),
        RowLock::for_no_key_update(),
        RowLock::for_update(),
    ];
    let compatible = [
        [true, true, true, false],
        [true, true, false, false],
        [true, false, false, false],
        [false, false, false, false],
    ];
    for (i, held) in strengths.iter().enumerate() {
        let mut owner = db.begin().unwrap();
        assert_eq!(owner.lock(pending(queue).unwrap(), *held).unwrap().len(), 2);
        for (j, requested) in strengths.iter().enumerate() {
            let mut peer = db.begin().unwrap();
            let result = peer.lock(pending(queue).unwrap(), requested.nowait());
            if compatible[i][j] {
                assert_eq!(result.unwrap().len(), 2);
            } else {
                assert!(matches!(
                    result,
                    Err(FetchError::Adapter(Error::LockNotAvailable))
                ));
            }
            peer.rollback().unwrap();
        }
        owner.commit().unwrap();
    }
    println!("All 16 pairs of row lock strengths matched PostgreSQL's conflict matrix.");
}

fn competing_workers(db: &Postgres<'_>, queue: Id) {
    let mut owner = db.begin().unwrap();
    let held = owner
        .lock_first(pending(queue).unwrap(), RowLock::for_update())
        .unwrap()
        .unwrap();
    assert_eq!(held.id.get(), 2);

    let mut second = db.begin().unwrap();
    assert_eq!(
        second.set_lock_timeout(Duration::ZERO),
        Err(Error::InvalidInput)
    );
    second.set_lock_timeout(Duration::from_millis(100)).unwrap();
    let timeout = "SELECT current_setting('lock_timeout')";
    assert_eq!(
        second.query(timeout, &[], 1).unwrap(),
        [vec![Some(b"100ms".to_vec())]]
    );
    assert_eq!(
        owner.query(timeout, &[], 1).unwrap(),
        [vec![Some(b"0".to_vec())]]
    );
    let result =
        second.savepoint(|tx| tx.lock_first(pending(queue).unwrap(), RowLock::for_update()));
    assert!(matches!(
        result,
        Err(SavepointError::Operation(FetchError::Adapter(
            Error::LockNotAvailable
        )))
    ));
    let job = claim(&mut second, queue, Id::new(20).unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(job.id.get(), 3);
    second.commit().unwrap();
    // The unclaimed job still exists but is locked by the owner.
    let worker = Id::new(10).unwrap();
    assert!(db
        .transaction(|tx| claim(tx, queue, worker))
        .unwrap()
        .is_none());
    assert_eq!(db.count_all(pending(queue).unwrap()).unwrap(), 1);
    println!("Recovered from a timeout and claimed job 3 while job 2 was locked.");

    let waiting = std::thread::spawn(move || {
        let db = Postgres::new(5432, "pack", "postgres").unwrap();
        let mut tx = db.begin().unwrap();
        let job = tx
            .lock_first(pending(queue).unwrap(), RowLock::for_update())
            .unwrap()
            .unwrap();
        let saved = assign(&mut tx, job, worker).unwrap().unwrap();
        tx.commit().unwrap();
        saved.id
    });
    // Do not release the lock until the server observes the waiting session.
    let start = Instant::now();
    loop {
        let rows = owner.query(
            "SELECT EXISTS (SELECT 1 FROM pg_catalog.pg_locks WHERE NOT granted AND pg_backend_pid() = ANY(pg_blocking_pids(pid)))",
            &[], 1
        ).unwrap();
        if rows == [vec![Some(b"t".to_vec())]] {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "waiter never blocked"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    owner.rollback().unwrap();
    assert_eq!(waiting.join().unwrap(), held.id);
    assert!(!db.exists(pending(queue).unwrap()).unwrap());
    println!("Rollback woke worker 10, which claimed job 2 and committed.");
}

fn main() {
    let db = Postgres::new(5432, "pack", "postgres").unwrap();
    install(&db).unwrap();
    let queue = Id::new(1).unwrap();
    compatibility(&db, queue);
    competing_workers(&db, queue);
}
