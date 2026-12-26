//! Disposable loopback stock reservations. No database socket is shared by workers.
mod store;
use pack_config::{Config, Error as ConfigError, Key};
use pack_db::{embed, EmbedValue, Jsonb, TransactionError};
use pack_http::{Request, Status};
use pack_http_server::{
    decode_json_body, Chain, ConnectionLimits, Dispatcher, Handler, HandlerFn, JsonBodyError,
    LoopbackServer, MiddlewareFn, Param, Response, ServerLimits, Shutdown,
};
use pack_log::{Field, Format, Level, Logger};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, Instant};
use store::{Failure, Operation, Store};

#[derive(Default)]
struct Counts {
    active: usize,
    peak: usize,
    contexts_dropped: usize,
}
struct Shared {
    ids: AtomicUsize,
    counts: Mutex<Counts>,
    logs: Mutex<Vec<u8>>,
    lost: AtomicUsize,
    origin: Instant,
}
struct Worker {
    index: usize,
    store: Store,
    shared: Arc<Shared>,
    stop: Shutdown,
    outcome: &'static str,
}

fn json(status: Status, body: &str) -> Response {
    Response::json(status, body.as_bytes().to_vec())
}
fn failure(worker: &mut Worker, failure: Failure) -> Response {
    let (status, outcome) = match failure {
        TransactionError::Begin(_) => (Status::ServiceUnavailable, "database_unavailable"),
        TransactionError::Operation(Operation::StockEmpty) => (Status::Conflict, "stock_empty"),
        TransactionError::Operation(Operation::Rejected) => {
            (Status::Conflict, "write_rejected_rolled_back")
        }
        TransactionError::Operation(Operation::Busy) => (Status::Conflict, "busy_rolled_back"),
        TransactionError::Operation(_) => {
            (Status::ServiceUnavailable, "database_failure_rolled_back")
        }
        TransactionError::Rollback { .. } => {
            (Status::ServiceUnavailable, "rollback_failed_reconcile")
        }
        TransactionError::Commit(_) => (Status::ServiceUnavailable, "commit_unknown_reconcile"),
    };
    worker.outcome = outcome;
    json(status, &format!("{{\"error\":\"{outcome}\"}}"))
}
fn audit(
    request: &Request,
    params: &[Param],
    worker: &mut Worker,
    next: &dyn Handler<Worker, ()>,
) -> Result<Option<Response>, ()> {
    let id = worker.shared.ids.fetch_add(1, Ordering::SeqCst) + 1;
    worker.outcome = "handled";
    let mut response = next
        .handle(request, params, worker)?
        .unwrap_or_else(|| Response::new(Status::NotFound, Vec::new()));
    response
        .append_header(b"X-Request-Id", id.to_string().as_bytes())
        .map_err(|_| ())?;
    let fields = [
        Field::Uint("request_id", id as u64),
        Field::Uint("worker", worker.index as u64),
        Field::Str("outcome", worker.outcome),
    ];
    let mut record = Vec::new();
    let ok = Logger::new(Level::Info, Format::Json, "stock_http")
        .log(
            &mut record,
            Level::Info,
            worker.shared.origin.elapsed().as_micros() as u64,
            "request finished",
            &fields,
        )
        .is_ok();
    let mut saved = false;
    if ok {
        if let Ok(mut sink) = worker.shared.logs.lock() {
            if sink.len() + record.len() <= 32768 {
                sink.extend_from_slice(&record);
                saved = true;
            }
        }
    }
    if !saved {
        worker.shared.lost.fetch_add(1, Ordering::SeqCst);
    }
    Ok(Some(response))
}
fn live(_: &Request, _: &[Param], _: &mut Worker) -> Result<Option<Response>, ()> {
    Ok(Some(json(Status::Ok, "{\"live\":true}")))
}
fn ready(_: &Request, _: &[Param], worker: &mut Worker) -> Result<Option<Response>, ()> {
    if worker.stop.is_requested() {
        return Ok(Some(json(Status::ServiceUnavailable, "{\"ready\":false}")));
    }
    let response = match worker.store.ready() {
        Ok(()) => json(Status::Ok, "{\"ready\":true}"),
        Err(error) => failure(worker, error),
    };
    Ok(Some(response))
}
fn inventory(_: &Request, _: &[Param], worker: &mut Worker) -> Result<Option<Response>, ()> {
    let response = match worker.store.inventory() {
        Ok(available) => json(Status::Ok, &format!("{{\"available\":{available}}}")),
        Err(error) => failure(worker, error),
    };
    Ok(Some(response))
}
fn reservations(_: &Request, _: &[Param], worker: &mut Worker) -> Result<Option<Response>, ()> {
    let response = match worker.store.reservations() {
        Ok(rows) => {
            let mut body = String::from("[");
            for (index, (id, units)) in rows.iter().enumerate() {
                if index != 0 {
                    body.push(',');
                }
                body.push_str(&format!("{{\"id\":{id},\"units\":{units}}}"));
            }
            body.push(']');
            json(Status::Ok, &body)
        }
        Err(error) => failure(worker, error),
    };
    Ok(Some(response))
}
embed! { struct ReservationInput { units: i64 } }
fn decode(bytes: &[u8]) -> Result<ReservationInput, JsonBodyError> {
    let json = Jsonb::parse(bytes).map_err(|_| JsonBodyError::InvalidJson)?;
    // This single numeric-member schema cannot contain a comma. Reject duplicates
    // without reparsing JSON; this is intentionally not a generic duplicate policy.
    if bytes.contains(&b',') {
        return Err(JsonBodyError::InvalidInput);
    }
    let value = ReservationInput::from_json(&json).map_err(|_| JsonBodyError::InvalidInput)?;
    if !(1..=5).contains(&value.units) {
        return Err(JsonBodyError::InvalidInput);
    }
    Ok(value)
}
fn reserve(request: &Request, _: &[Param], worker: &mut Worker) -> Result<Option<Response>, ()> {
    let input = match decode_json_body(request, 128, decode) {
        Ok(input) => input,
        Err(error) => {
            worker.outcome = "invalid_input";
            return Ok(Some(json(error.status(), "{\"error\":\"invalid_input\"}")));
        }
    };
    let response = match worker.store.reserve(input.units) {
        Ok((id, available)) => {
            worker.outcome = "committed";
            json(
                Status::Created,
                &format!("{{\"id\":{id},\"available\":{available}}}"),
            )
        }
        Err(error) => failure(worker, error),
    };
    Ok(Some(response))
}
fn stop(_: &Request, _: &[Param], worker: &mut Worker) -> Result<Option<Response>, ()> {
    worker.stop.request();
    worker.outcome = "draining";
    Ok(Some(json(Status::Ok, "{\"stopping\":true}")))
}
fn routes() -> impl Handler<Worker, ()> + Send {
    let mut routes = Dispatcher::http();
    assert!(routes.route(b"GET", b"/live", HandlerFn(live)));
    assert!(routes.route(b"GET", b"/ready", HandlerFn(ready)));
    assert!(routes.route(b"GET", b"/inventory", HandlerFn(inventory)));
    assert!(routes.route(b"GET", b"/reservations", HandlerFn(reservations)));
    assert!(routes.route(b"POST", b"/reservations", HandlerFn(reserve)));
    assert!(routes.route(b"POST", b"/stop", HandlerFn(stop)));
    Chain::new(MiddlewareFn(audit), routes)
}
struct Settings {
    http_port: u16,
    db_port: u16,
}

impl Settings {
    fn load() -> Result<Self, ConfigError> {
        let file = std::env::var_os("STOCK_CONFIG_FILE").map(std::path::PathBuf::from);
        let mut config = Config::load(
            &[Key::Public("STOCK_HTTP_PORT"), Key::Public("STOCK_DB_PORT")],
            file.as_deref(),
        )?;
        if let Some(port) = std::env::args_os().nth(1) {
            config.set(
                "STOCK_HTTP_PORT",
                port.into_string()
                    .map_err(|_| ConfigError::Encoding("STOCK_HTTP_PORT"))?,
            )?;
        }
        Ok(Self {
            http_port: config.value("STOCK_HTTP_PORT", Some(0))?,
            db_port: config.bounded("STOCK_DB_PORT", Some(5432), 1, u16::MAX)?,
        })
    }
}

fn main() {
    let settings = Settings::load().unwrap_or_else(|error| {
        eprintln!("{error}");
        std::process::exit(2);
    });
    let stop = Shutdown::new();
    let shared = Arc::new(Shared {
        ids: AtomicUsize::new(0),
        counts: Mutex::new(Counts::default()),
        logs: Mutex::new(Vec::new()),
        lost: AtomicUsize::new(0),
        origin: Instant::now(),
    });
    let mut workers = Vec::new();
    for index in 0..2 {
        workers.push((
            routes(),
            Worker {
                index,
                store: Store::new(settings.db_port, shared.clone()),
                shared: shared.clone(),
                stop: stop.clone(),
                outcome: "idle",
            },
        ));
    }
    let server = LoopbackServer::bind(settings.http_port).unwrap();
    println!("Ready {}", server.local_addr().unwrap());
    let limits = ServerLimits {
        connection: ConnectionLimits {
            max_head: 8192,
            max_body: 256,
            max_response_body: 1024,
            max_requests: 8,
        },
        max_connections: 64,
        io_timeout: Duration::from_secs(2),
        accept_poll: Duration::from_millis(10),
    };
    let result = server.serve_concurrent(workers, limits, &stop, Duration::from_secs(10));
    let failed = result.is_err();
    let counts = shared.counts.lock().unwrap();
    match result {
        Ok(report) => println!(
            "Stopped {:?} connections={} requests={} active={} peak={} contexts={}",
            report.end,
            report.connections,
            report.requests,
            counts.active,
            counts.peak,
            counts.contexts_dropped
        ),
        Err(_) => println!(
            "Stopped Error active={} peak={} contexts={}",
            counts.active, counts.peak, counts.contexts_dropped
        ),
    }
    drop(counts);
    let logs = shared.logs.lock().unwrap();
    print!("{}", std::str::from_utf8(&logs).unwrap());
    println!("Logs dropped={}", shared.lost.load(Ordering::SeqCst));
    drop(logs);
    if failed {
        std::process::exit(1);
    }
}
