//! Bounded owned workers. No application queue and no shared mutable context.
use super::super::{Handler, Param, Response};
use super::{
    connection, LoopbackServer, RequestStream, ServeError, ServerEnd, ServerLimits, Shutdown,
};
use pack_http::Request;
use std::cell::Cell;
use std::io::{self, ErrorKind};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Eq, PartialEq)]
pub struct ConcurrentReport {
    pub connections: usize,
    pub requests: usize,
    pub io_failures: usize,
    pub end: ServerEnd,
}
#[derive(Debug)]
pub enum ConcurrentFailure<E> {
    Serve(ServeError<E>),
    WorkerPanic,
}
struct Admission {
    listener: Option<TcpListener>,
    accepted: usize,
}
#[derive(Default)]
struct WorkerReport {
    connections: usize,
    requests: usize,
    io_failures: usize,
}
struct WorkerExit {
    shutdown: Shutdown,
    finished: Arc<AtomicUsize>,
    clean: bool,
}
impl Drop for WorkerExit {
    fn drop(&mut self) {
        if !self.clean {
            self.shutdown.request();
        }
        self.finished.fetch_add(1, Ordering::SeqCst);
    }
}
struct Counted<H> {
    next: H,
    requests: Cell<usize>,
}
impl<C, E, H: Handler<C, E>> Handler<C, E> for Counted<H> {
    fn handle(
        &self,
        request: &Request,
        params: &[Param],
        context: &mut C,
    ) -> Result<Option<Response>, E> {
        self.requests.set(self.requests.get() + 1);
        self.next.handle(request, params, context)
    }
}

fn worker<C, E, H: Handler<C, E>>(
    admission: Arc<Mutex<Admission>>,
    handler: H,
    mut context: C,
    limits: ServerLimits,
    shutdown: &Shutdown,
    timeout: Duration,
) -> Result<WorkerReport, ServeError<E>> {
    let mut report = WorkerReport::default();
    let counted = Counted {
        next: handler,
        requests: Cell::new(0),
    };
    loop {
        if shutdown.is_requested() {
            return Ok(report);
        }
        // The only shared lock covers a nonblocking accept and its budget counter.
        // No handler, read, write or sleep runs while it is held.
        let accepted = {
            let mut state = admission
                .lock()
                .map_err(|_| ServeError::Io(io::Error::other("admission poisoned")))?;
            if shutdown.is_requested() || state.accepted >= limits.max_connections {
                return Ok(report);
            }
            let listener = match &state.listener {
                Some(listener) => listener,
                None => return Ok(report),
            };
            match listener.accept() {
                Ok((stream, _)) => {
                    state.accepted += 1;
                    Some(stream)
                }
                Err(error)
                    if error.kind() == ErrorKind::WouldBlock
                        || error.kind() == ErrorKind::Interrupted =>
                {
                    None
                }
                Err(error) => return Err(ServeError::Io(error)),
            }
        };
        let stream = match accepted {
            Some(stream) => stream,
            None => {
                std::thread::sleep(limits.accept_poll);
                continue;
            }
        };
        report.connections += 1;
        let result = match RequestStream::new(stream, limits.io_timeout, Some(timeout)) {
            Ok(mut stream) => connection(
                &mut stream,
                &counted,
                &mut context,
                limits.connection,
                shutdown,
            ),
            Err(error) => Err(ServeError::Io(error)),
        };
        report.requests = counted.requests.get();
        match result {
            Ok(_) => {}
            // Isolate a client's transport/deadline failure. Never retry its handler.
            Err(ServeError::Io(_)) => report.io_failures += 1,
            Err(error) => return Err(error),
        }
    }
}

impl LoopbackServer {
    /// Transfer 1..=32 owned handler/context pairs to fixed workers and join all.
    /// Each worker serves one timed connection at a time. The caller explicitly
    /// chooses any shared application state. No worker/context is detached.
    pub fn serve_concurrent<C, E, H>(
        self,
        workers: Vec<(H, C)>,
        limits: ServerLimits,
        shutdown: &Shutdown,
        request_timeout: Duration,
    ) -> Result<ConcurrentReport, ConcurrentFailure<E>>
    where
        C: Send + 'static,
        E: Send + 'static,
        H: Handler<C, E> + Send + 'static,
    {
        if workers.is_empty()
            || workers.len() > 32
            || !limits.connection.valid()
            || limits.max_connections == 0
            || limits.io_timeout.is_zero()
            || limits.accept_poll.is_zero()
            || request_timeout.is_zero()
            || limits
                .max_connections
                .checked_mul(limits.connection.max_requests)
                .is_none()
        {
            return Err(ConcurrentFailure::Serve(ServeError::InvalidLimits));
        }
        if shutdown.is_requested() {
            return Ok(ConcurrentReport {
                connections: 0,
                requests: 0,
                io_failures: 0,
                end: ServerEnd::Shutdown,
            });
        }
        self.listener
            .set_nonblocking(true)
            .map_err(|e| ConcurrentFailure::Serve(ServeError::Io(e)))?;
        let admission = Arc::new(Mutex::new(Admission {
            listener: Some(self.listener),
            accepted: 0,
        }));
        let finished = Arc::new(AtomicUsize::new(0));
        let mut joins = Vec::new();
        let mut failure = None;
        for (handler, context) in workers {
            let state = admission.clone();
            let stop = shutdown.clone();
            let done = finished.clone();
            let started = std::thread::Builder::new().spawn(move || {
                let mut guard = WorkerExit {
                    shutdown: stop.clone(),
                    finished: done,
                    clean: false,
                };
                let result = worker(state, handler, context, limits, &stop, request_timeout);
                if result.is_err() {
                    stop.request();
                }
                guard.clean = true;
                result
            });
            match started {
                Ok(join) => joins.push(join),
                Err(error) => {
                    shutdown.request();
                    failure = Some(ConcurrentFailure::Serve(ServeError::Io(error)));
                    break;
                }
            }
        }
        // The caller remains responsive while workers run, and closes admission
        // before waiting for cooperative handlers and timed I/O to finish.
        while finished.load(Ordering::SeqCst) < joins.len() {
            if let Ok(mut state) = admission.lock() {
                if shutdown.is_requested() || state.accepted >= limits.max_connections {
                    state.listener.take();
                }
            }
            std::thread::sleep(limits.accept_poll);
        }
        if let Ok(mut state) = admission.lock() {
            state.listener.take();
        }
        let mut report = ConcurrentReport {
            connections: 0,
            requests: 0,
            io_failures: 0,
            end: ServerEnd::ConnectionBudget,
        };
        for join in joins {
            match join.join() {
                Ok(Ok(worker)) => {
                    report.connections += worker.connections;
                    report.requests += worker.requests;
                    report.io_failures += worker.io_failures;
                }
                Ok(Err(error)) => {
                    if failure.is_none() {
                        failure = Some(ConcurrentFailure::Serve(error));
                    }
                }
                Err(_) => {
                    shutdown.request();
                    if failure.is_none() {
                        failure = Some(ConcurrentFailure::WorkerPanic);
                    }
                }
            }
        }
        if shutdown.is_requested() {
            report.end = ServerEnd::Shutdown;
        }
        match failure {
            Some(error) => Err(error),
            None => Ok(report),
        }
    }
}
