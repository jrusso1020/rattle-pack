//! Independent-client lifecycle acceptance for bounded owned workers.
use pack_http::{Request, Status};
use pack_http_server::{HandlerFn, LoopbackServer, Param, Response, ServerLimits, Shutdown};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc,
};
use std::time::{Duration, Instant};
struct App {
    stop: Shutdown,
    active: Arc<AtomicBool>,
    after: Arc<AtomicUsize>,
    drops: Arc<AtomicUsize>,
}
impl Drop for App {
    fn drop(&mut self) {
        self.drops.fetch_add(1, Ordering::SeqCst);
    }
}
fn handle(request: &Request, _: &[Param], app: &mut App) -> Result<Option<Response>, ()> {
    let body = if request.target == b"/slow" {
        app.active.store(true, Ordering::SeqCst);
        println!("Entered slow");
        let started = Instant::now();
        while !app.stop.is_requested() && started.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(200));
        app.active.store(false, Ordering::SeqCst);
        "drained"
    } else if request.target == b"/fast" {
        if app.active.load(Ordering::SeqCst) {
            "independent"
        } else {
            "fast"
        }
    } else if request.target == b"/stop" {
        app.stop.request();
        "stopping"
    } else {
        app.after.fetch_add(1, Ordering::SeqCst);
        "unexpected"
    };
    Ok(Some(Response::text(Status::Ok, body)))
}
fn main() {
    let budget = std::env::args().nth(1).as_deref() == Some("budget");
    let stop = Shutdown::new();
    let active = Arc::new(AtomicBool::new(false));
    let after = Arc::new(AtomicUsize::new(0));
    let drops = Arc::new(AtomicUsize::new(0));
    let mut workers = Vec::new();
    for _ in 0..2 {
        workers.push((
            HandlerFn(handle),
            App {
                stop: stop.clone(),
                active: active.clone(),
                after: after.clone(),
                drops: drops.clone(),
            },
        ));
    }
    let server = LoopbackServer::bind(0).unwrap();
    println!("Ready {}", server.local_addr().unwrap());
    let limits = ServerLimits {
        io_timeout: Duration::from_millis(200),
        max_connections: if budget { 2 } else { 16 },
        ..ServerLimits::default()
    };
    let report = server
        .serve_concurrent(workers, limits, &stop, Duration::from_secs(2))
        .unwrap();
    println!(
        "Stopped {:?} connections={} requests={} io_failures={} contexts={} after={}",
        report.end,
        report.connections,
        report.requests,
        report.io_failures,
        drops.load(Ordering::SeqCst),
        after.load(Ordering::SeqCst)
    );
}
