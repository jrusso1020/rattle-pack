//! Run scripts/showcase locks against an empty disposable PostgreSQL database.
use pack_db::postgres::{Error, PgTransaction, PoolOptions};
use pack_db::schema::{BigInt, Change, Column, Kind, Table};
use pack_db::{
    model, BuildError, Database, FetchError, Id, LockingSession, Migration, Order, PageLimit,
    Postgres, PostgresSchema, RowLock, SavepointError, SavepointSession, Select, Session,
    TransactionError, WriteError, WriteSession,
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

// Reusing a backend must not carry session settings, locks or cached SQL
// from the previous worker into the next checkout.
fn reuse_worker(db: &Postgres<'_>, queue: Id) {
    let mut first = db.begin().unwrap();
    let identity = "SELECT pg_backend_pid(), current_setting('search_path')";
    let initial = first.query(identity, &[], 1).unwrap();
    first
        .lock(pending(queue).unwrap(), RowLock::for_share())
        .unwrap();
    first
        .query(
            "SELECT set_config('search_path', 'pg_catalog', false), pg_advisory_lock(42)",
            &[],
            1,
        )
        .unwrap();
    first.commit().unwrap();
    assert_eq!(db.pool_stats().unwrap().idle, 1);
    assert_eq!(db.select(identity, &[], 1).unwrap(), initial);

    let mut next = db.begin().unwrap();
    assert_eq!(next.query(identity, &[], 1).unwrap(), initial);
    let clean = next.query(
        "SELECT NOT EXISTS (SELECT FROM pg_prepared_statements) AND NOT EXISTS (SELECT FROM pg_locks WHERE pid = pg_backend_pid() AND locktype = 'advisory')",
        &[], 1,
    ).unwrap();
    assert_eq!(clean, [vec![Some(b"t".to_vec())]]);
    next.rollback().unwrap();
    println!("Reused the same backend with its original search path, no advisory lock and no prepared statements.");
}

// Two workers can borrow connections. Refuse overflow instead of queuing it.
// Keep one transaction open while the other worker returns its connection.
fn idle_workers(db: &Postgres<'_>) {
    let options = PoolOptions::new(2, Duration::from_secs(1))
        .max_waiters(0)
        .idle_timeout(Duration::from_millis(100));
    let workers = db.with_pool_options(options).unwrap();
    let mut active = workers.begin().unwrap();
    let mut other = workers.begin().unwrap();
    assert!(matches!(workers.begin(), Err(Error::PoolQueueFull)));

    let pid = "SELECT pg_backend_pid()";
    let retained = active.query(pid, &[], 1).unwrap();
    let returned = other.query(pid, &[], 1).unwrap();
    other.commit().unwrap();

    // Observe the server from outside the pool so the check cannot itself
    // trigger retirement or reuse the connection we are waiting for.
    let gone = "SELECT NOT EXISTS (SELECT FROM pg_stat_activity WHERE pid = $1::int)";
    let start = Instant::now();
    let id = returned[0][0].as_deref().unwrap();
    while db.select(gone, &[id], 1).unwrap() != [vec![Some(b"t".to_vec())]] {
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "idle backend still running"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let stats = workers.pool_stats().unwrap();
    assert_eq!((stats.busy, stats.idle, stats.retired), (1, 0, 1));
    assert_eq!(active.query(pid, &[], 1).unwrap(), retained);
    assert_ne!(workers.select(pid, &[], 1).unwrap(), returned);
    active.rollback().unwrap();
    println!("Retired the idle backend while the other worker kept its transaction.");
}

fn wait_for_peer(owner: &mut PgTransaction) {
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
}

// The owner holds one slot and a row lock. Reuse the other slot, then
// cancel a blocked read without asking the pool for a third connection.
fn cancel_waiter(db: &Postgres<'_>, owner: &mut PgTransaction, queue: Id) {
    let pid = "SELECT pg_backend_pid()";
    let mut previous = db.begin().unwrap();
    let stale = previous.cancel_token().unwrap();
    let backend = previous.query(pid, &[], 1).unwrap();
    previous.commit().unwrap();

    let mut peer = db.begin().unwrap();
    assert_eq!(peer.query(pid, &[], 1).unwrap(), backend);
    let cancel = peer.cancel_token().unwrap();
    assert!(!cancel.cancel_query().unwrap());
    let job = Job::insert()
        .unwrap()
        .set(Job::queue().unwrap(), &queue)
        .unwrap();
    peer.insert(job).unwrap().unwrap();
    let waiting = std::thread::spawn(move || {
        let result = peer.lock_first(pending(queue).unwrap(), RowLock::for_update());
        assert!(matches!(
            result,
            Err(FetchError::Adapter(Error::QueryCanceled))
        ));
        assert_eq!(peer.query(pid, &[], 1), Err(Error::TransactionAborted));
        peer.rollback().unwrap();
    });
    wait_for_peer(owner);
    assert!(!stale.cancel_query().unwrap());
    assert!(cancel.cancel_query().unwrap());
    assert!(!cancel.cancel_query().unwrap());
    waiting.join().unwrap();

    assert_eq!(db.pool_stats().unwrap().idle, 0);
    assert_ne!(db.select(pid, &[], 1).unwrap(), backend);
    assert_eq!(db.count_all(pending(queue).unwrap()).unwrap(), 1);
    println!("Canceled the blocked worker and rolled back its insert. The earlier handle stayed inactive.");
}

// Standalone reads and typed writes use the same client. Each checkout
// delivers a different handle, even when PostgreSQL reuses the backend.
fn cancel_standalone(db: &Postgres<'static>, owner: &mut PgTransaction, queue: Id) {
    let (send, handles) = std::sync::mpsc::channel();
    let client = db.with_cancel_listener(move |token| {
        assert!(send.send(token).is_ok());
    });
    let receive = || handles.recv_timeout(Duration::from_secs(1)).unwrap();
    let jobs = client.all(pending(queue).unwrap()).unwrap();
    assert_eq!(jobs.len(), 1);
    let stale = receive();

    let lock = "SELECT pg_advisory_xact_lock(71)";
    owner.query(lock, &[], 1).unwrap();
    let reader = client.clone();
    let read = std::thread::spawn(move || reader.select(lock, &[], 1));
    wait_for_peer(owner);
    assert!(!stale.cancel_query().unwrap());
    assert!(receive().cancel_query().unwrap());
    assert_eq!(read.join().unwrap(), Err(Error::QueryCanceled));
    assert_eq!(db.pool_stats().unwrap().idle, 0);

    let job = &jobs[0];
    let change = Job::update(Job::id().unwrap(), &job.id)
        .unwrap()
        .filter(Job::queue().unwrap(), &job.queue)
        .unwrap()
        .set(Job::worker().unwrap(), &Id::new(30).unwrap())
        .unwrap();
    let write = std::thread::spawn(move || {
        assert!(matches!(
            client.update(change),
            Err(TransactionError::Operation(WriteError::Adapter(
                Error::QueryCanceled
            )))
        ));
    });
    wait_for_peer(owner);
    assert!(receive().cancel_query().unwrap());
    write.join().unwrap();
    assert_eq!(db.count_all(pending(queue).unwrap()).unwrap(), 1);
    println!("Canceled a standalone read and a typed update. The job is still available.");
}

fn competing_workers(db: &Postgres<'static>, queue: Id) {
    let mut owner = db.begin().unwrap();
    let held = owner
        .lock_first(pending(queue).unwrap(), RowLock::for_update())
        .unwrap()
        .unwrap();
    assert_eq!(held.id.get(), 2);

    let mut second = db.begin().unwrap();
    assert!(matches!(db.begin(), Err(Error::PoolTimeout)));
    assert_eq!(db.pool_stats().unwrap().timeouts, 1);

    // The entire statement has a deadline, including time waiting for the
    // owner. Rolling back this savepoint also restores the previous budget.
    let budget = "SELECT current_setting('statement_timeout')";
    let before = second.query(budget, &[], 1).unwrap();
    let canceled = second.savepoint(|tx| {
        tx.set_statement_timeout(Duration::from_millis(100))
            .map_err(FetchError::Adapter)?;
        tx.lock_first(pending(queue).unwrap(), RowLock::for_update())
    });
    assert!(matches!(
        canceled,
        Err(SavepointError::Operation(FetchError::Adapter(
            Error::QueryCanceled
        )))
    ));
    assert_eq!(second.query(budget, &[], 1).unwrap(), before);
    println!("The blocked statement was canceled. Its savepoint restored the previous budget.");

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

    cancel_waiter(db, &mut owner, queue);
    cancel_standalone(db, &mut owner, queue);

    let peer = db.clone();
    let waiting = std::thread::spawn(move || {
        let mut tx = peer.begin().unwrap();
        let job = tx
            .lock_first(pending(queue).unwrap(), RowLock::for_update())
            .unwrap()
            .unwrap();
        let saved = assign(&mut tx, job, worker).unwrap().unwrap();
        tx.commit().unwrap();
        saved.id
    });
    wait_for_peer(&mut owner);
    owner.rollback().unwrap();
    assert_eq!(waiting.join().unwrap(), held.id);
    assert!(!db.exists(pending(queue).unwrap()).unwrap());
    println!("Rollback woke worker 10, which claimed job 2 and committed.");
}

fn main() {
    let db = Postgres::new(5432, "pack", "postgres").unwrap();
    install(&db).unwrap();
    idle_workers(&db);
    let queue = Id::new(1).unwrap();
    let db = db
        .with_pool(2, Duration::ZERO)
        .unwrap()
        .with_statement_cache(4)
        .unwrap();
    reuse_worker(&db, queue);
    compatibility(&db, queue);
    competing_workers(&db, queue);
}
