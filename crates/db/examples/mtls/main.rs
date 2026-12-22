//! Run scripts/test-mtls with a disposable PostgreSQL cluster and stunnel.
#[cfg(unix)]
use pack_db::{model, Database, Id, Postgres, Session, WriteSession};

#[cfg(unix)]
model! {
    pub struct Shipment("shipments") {
        #[generated]
        pub id: Id,
        pub depot: Id,
    }
}

#[cfg(unix)]
fn main() {
    use pack_db::postgres::Error;
    use std::time::{Duration, Instant};

    let mut args = std::env::args().skip(1);
    let socket = args.next().expect("private socket path");
    let db = Postgres::via_mtls_proxy(&socket, "pack", "pack_worker").unwrap();
    let identity = "SELECT pg_backend_pid(), current_user";
    match args.next().as_deref() {
        Some("plaintext") => {
            assert_eq!(
                db.select(identity, &[], 1),
                Err(Error::UnsupportedAuthentication)
            );
            return;
        }
        Some("missing") => {
            assert_eq!(db.select(identity, &[], 1), Err(Error::Rejected));
            return;
        }
        Some("untrusted") => {
            assert_eq!(db.select(identity, &[], 1), Err(Error::Unavailable));
            return;
        }
        None => {}
        _ => panic!("unexpected test mode"),
    }
    let other = Postgres::via_mtls_proxy(&socket, "pack", "other_worker").unwrap();
    assert_eq!(other.select(identity, &[], 1), Err(Error::Rejected));
    let db = db.with_pool(2, Duration::ZERO).unwrap();
    let mut tx = db.begin().unwrap();
    let backend = tx.query(identity, &[], 1).unwrap();
    assert_eq!(backend[0][1].as_deref(), Some(b"pack_worker".as_slice()));
    let row = |depot| {
        Shipment::insert()
            .unwrap()
            .set(Shipment::depot().unwrap(), &Id::new(depot).unwrap())
            .unwrap()
    };
    tx.insert(row(1)).unwrap().unwrap();
    tx.commit().unwrap();

    let mut waiter = db.begin().unwrap();
    assert_eq!(waiter.query(identity, &[], 1).unwrap(), backend);
    waiter.insert(row(2)).unwrap().unwrap();
    let mut owner = db.begin().unwrap();
    let lock = "SELECT pg_advisory_xact_lock(42)";
    owner.query(lock, &[], 1).unwrap();
    let token = waiter.cancel_token().unwrap();
    let task = std::thread::spawn(move || {
        assert_eq!(waiter.query(lock, &[], 1), Err(Error::QueryCanceled));
        waiter.rollback().unwrap();
    });
    let blocked = "SELECT 1 FROM pg_catalog.pg_locks WHERE NOT granted
        AND pg_backend_pid() = ANY(pg_blocking_pids(pid))";
    let start = Instant::now();
    while owner.query(blocked, &[], 1).unwrap().is_empty() {
        assert!(start.elapsed() < Duration::from_secs(2));
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(token.cancel_query().unwrap());
    task.join().unwrap();
    owner.rollback().unwrap();
    println!("Certificate identity, pooled insert and cancellation passed.");
}

#[cfg(not(unix))]
fn main() {
    eprintln!("This example requires Unix sockets.");
    std::process::exit(1);
}
