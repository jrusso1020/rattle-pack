//! Disposable synthetic example. Arguments are a PEM trust file and HTTPS origin.
use pack_otlp::{exporter, Bounds, Context, Operation, Recorded};
use std::time::Duration;

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let bounds = Bounds {
        capacity: 3,
        batch: 2,
        timeout: Duration::from_millis(500),
    };
    let (recorder, mut worker) = exporter(
        &args[2],
        "127.0.0.1".parse().unwrap(),
        &args[1],
        Some("synthetic-only"),
        bounds,
    )
    .unwrap();
    let start = 1_800_000_000_000_000_000;
    let server = Context::root([1; 16], [2; 8], true).unwrap();
    let db = server.child([3; 8]).unwrap();
    let client = server.child([4; 8]).unwrap();
    assert_eq!(
        recorder.record(
            &server,
            None,
            Operation::HttpServer,
            start,
            start + 900,
            false
        ),
        Recorded::Queued
    );
    assert_eq!(
        recorder.record(
            &db,
            Some(&server),
            Operation::Database,
            start + 5,
            start + 100,
            true
        ),
        Recorded::Queued
    );
    assert_eq!(
        recorder.record(
            &client,
            Some(&server),
            Operation::HttpClient,
            start + 150,
            start + 700,
            false
        ),
        Recorded::Queued
    );
    assert_eq!(
        recorder.record(
            &server,
            None,
            Operation::HttpServer,
            start,
            start + 900,
            false
        ),
        Recorded::Full
    );
    // In a service, move the worker to a dedicated thread at startup.
    std::thread::spawn(move || {
        for _ in 0..3 {
            println!("{:?}", worker.flush());
        }
    })
    .join()
    .unwrap();
}
