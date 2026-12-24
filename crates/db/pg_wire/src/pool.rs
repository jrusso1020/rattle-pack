//! One pool belongs to a single endpoint, database and role.
use super::statement::Cache;
use super::Stream;
use super::{
    exchange, prepare, read_message, terminate, verified, CancelToken, Cycle, Error, AUTOCOMMIT,
};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{Builder, JoinHandle};
use std::time::{Duration, Instant};

/// Settings for one pool. Validated by [super::LocalRepo::with_pool_options].
#[derive(Clone, Copy, Debug)]
#[must_use]
pub struct PoolOptions {
    capacity: usize,
    wait: Duration,
    max_waiters: Option<usize>,
    idle_timeout: Option<Duration>,
}

impl PoolOptions {
    /// Allow 1 to 64 connections. A zero wait fails fast when all slots are busy.
    /// By default the queue has no count limit and idle connections do not expire.
    pub fn new(capacity: usize, wait: Duration) -> Self {
        Self {
            capacity,
            wait,
            max_waiters: None,
            idle_timeout: None,
        }
    }

    /// Limit callers queued for a slot. Zero disables queuing.
    pub fn max_waiters(mut self, limit: usize) -> Self {
        self.max_waiters = Some(limit);
        self
    }

    /// Retire unused sockets in the background after this positive duration.
    pub fn idle_timeout(mut self, timeout: Duration) -> Self {
        self.idle_timeout = Some(timeout);
        self
    }
}

/// A point-in-time snapshot of a shared pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PoolStats {
    pub capacity: usize,
    /// Includes connections opening, being checked or being reset.
    pub busy: usize,
    pub idle: usize,
    pub waiting: usize,
    /// Checkouts that exhausted the wait budget since pool creation.
    pub timeouts: u64,
    /// Callers refused because the configured waiting queue was full.
    pub queue_full: u64,
    /// Connections retired by the idle timeout.
    pub retired: u64,
}

// Startup state follows the physical socket across borrows.
pub(super) struct Socket {
    pub(super) stream: Stream,
    pub(super) backend: Option<super::Backend>,
    pub(super) statements: Option<Cache>,
}

struct Idle {
    socket: Socket,
    since: Instant,
}

#[derive(Default)]
struct State {
    busy: usize,
    waiting: usize,
    timeouts: u64,
    queue_full: u64,
    retired: u64,
    idle: VecDeque<Idle>,
    stopping: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    // Return order is timestamp order. A new idle connection can only
    // become the earliest deadline when the deque was previously empty.
    fn retire(&self, timeout: Duration) {
        let mut state = self.lock();
        while !state.stopping {
            let Some(oldest) = state.idle.front() else {
                state = self.changed.wait(state).unwrap_or_else(|e| e.into_inner());
                continue;
            };
            let remaining = timeout.saturating_sub(oldest.since.elapsed());
            if remaining.is_zero() {
                let expired = state.idle.pop_front();
                state.retired = state.retired.saturating_add(1);
                drop(state);
                drop(expired);
                state = self.lock();
            } else {
                (state, _) = self
                    .changed
                    .wait_timeout(state, remaining)
                    .unwrap_or_else(|e| e.into_inner());
            }
        }
    }
}

pub(super) struct Pool {
    options: PoolOptions,
    shared: Arc<Shared>,
    available: Condvar,
    worker: Option<JoinHandle<()>>,
}

impl Pool {
    pub(super) fn new(options: PoolOptions) -> Result<Arc<Self>, Error> {
        if !(1..=64).contains(&options.capacity) || options.idle_timeout == Some(Duration::ZERO) {
            return Err(Error::InvalidInput);
        }
        let shared = Arc::new(Shared::default());
        let worker = if let Some(timeout) = options.idle_timeout {
            let state = shared.clone();
            Some(
                Builder::new()
                    .spawn(move || state.retire(timeout))
                    .map_err(|_| Error::Unavailable)?,
            )
        } else {
            None
        };
        Ok(Arc::new(Self {
            options,
            shared,
            available: Condvar::new(),
            worker,
        }))
    }

    pub(super) fn stats(&self) -> PoolStats {
        let state = self.shared.lock();
        PoolStats {
            capacity: self.options.capacity,
            busy: state.busy,
            idle: state.idle.len(),
            waiting: state.waiting,
            timeouts: state.timeouts,
            queue_full: state.queue_full,
            retired: state.retired,
        }
    }

    fn reserve(self: &Arc<Self>) -> Result<Permit, Error> {
        let mut state = self.shared.lock();
        let options = self.options;
        if state.busy == options.capacity {
            if !options.wait.is_zero() {
                if options.max_waiters.is_some_and(|n| state.waiting >= n) {
                    state.queue_full = state.queue_full.saturating_add(1);
                    return Err(Error::PoolQueueFull);
                }
                state.waiting += 1;
                (state, _) = self
                    .available
                    .wait_timeout_while(state, options.wait, |s| s.busy == options.capacity)
                    .unwrap_or_else(|e| e.into_inner());
                state.waiting -= 1;
            }
            if state.busy == options.capacity {
                state.timeouts = state.timeouts.saturating_add(1);
                return Err(Error::PoolTimeout);
            }
        }
        state.busy += 1;
        // The timer thread may not have run yet. Check age before any probe.
        let candidate = state.idle.pop_back();
        let expired = candidate.as_ref().is_some_and(|idle| {
            options
                .idle_timeout
                .is_some_and(|limit| idle.since.elapsed() >= limit)
        });
        if expired {
            state.retired = state.retired.saturating_add(1);
        }
        drop(state);
        let idle = if expired {
            None
        } else {
            candidate.map(|i| i.socket)
        };
        Ok(Permit {
            pool: self.clone(),
            idle,
        })
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        // The worker owns only Shared, so the last client or permit can stop it.
        if let Some(worker) = self.worker.take() {
            self.shared.lock().stopping = true;
            self.shared.changed.notify_one();
            let _ = worker.join();
        }
    }
}

// No network operations under the mutex. Taking idle leaves the permit
// empty until the borrower explicitly returns a confirmed clean connection.
struct Permit {
    pool: Arc<Pool>,
    idle: Option<Socket>,
}

impl Drop for Permit {
    fn drop(&mut self) {
        let mut state = self.pool.shared.lock();
        state.busy -= 1;
        if let Some(socket) = self.idle.take() {
            if state.idle.is_empty() && self.pool.worker.is_some() {
                self.pool.shared.changed.notify_one();
            }
            state.idle.push_back(Idle {
                socket,
                since: Instant::now(),
            });
        }
        self.pool.available.notify_one();
    }
}

pub(super) struct Connection {
    pub(super) socket: Socket,
    // This handle belongs to the checkout. It never enters the idle queue.
    pub(super) cancel: Option<CancelToken>,
    permit: Option<Permit>,
    retain_statements: bool,
}

impl Connection {
    pub(super) fn open(
        pool: Option<&Arc<Pool>>,
        connect: impl FnOnce() -> Result<Socket, Error>,
    ) -> Result<Self, Error> {
        let mut permit = pool.map(Pool::reserve).transpose()?;
        let idle = permit.as_mut().and_then(|p| p.idle.take());
        // Replace a stale socket only before sending any application work.
        let socket = match idle.and_then(|mut s| probe(&mut s.stream).ok().map(|_| s)) {
            Some(socket) => socket,
            None => connect()?,
        };
        Ok(Self {
            socket,
            permit,
            cancel: None,
            retain_statements: false,
        })
    }

    // A client sharing this pool may have opted out or selected a different
    // bound. Flush incompatible names before any application work can run.
    pub(super) fn configure_cache(&mut self, capacity: usize) -> Result<(), Error> {
        if self
            .socket
            .statements
            .as_ref()
            .is_some_and(|cache| cache.capacity() != capacity)
        {
            reset(&mut self.socket.stream)?;
            self.socket.statements = None;
        }
        self.retain_statements = capacity > 0;
        Ok(())
    }

    pub(super) fn finish_transaction(mut self, result: &Result<(), Error>, cache: Cache) {
        if self.retain_statements && cache.reusable() {
            self.socket.statements = Some(cache);
        }
        self.finish(result);
    }

    pub(super) fn cancel_token(&mut self) -> Result<CancelToken, Error> {
        if self.socket.backend.is_none() {
            return Err(Error::Unavailable);
        }
        Ok(self.cancel.get_or_insert_with(CancelToken::new).clone())
    }

    pub(super) fn cancel_requested(&self) -> bool {
        self.cancel.as_ref().is_some_and(CancelToken::requested)
    }

    // Only application operations activate the handle. In particular, an
    // already committed autocommit result stays authoritative in a race.
    pub(super) fn operation<T>(
        &mut self,
        execute: impl FnOnce(&mut Stream) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let _active = match &self.cancel {
            Some(token) => {
                Some(token.activate(self.socket.backend.clone().ok_or(Error::Unavailable)?)?)
            }
            None => None,
        };
        execute(&mut self.socket.stream)
    }

    // Cleanup is separate from the caller's already confirmed outcome.
    pub(super) fn finish<T>(mut self, result: &Result<T, Error>) {
        if !super::synchronized(result) || self.cancel_requested() {
            return;
        }
        if let (Ok(_), Some(permit)) = (result, &mut self.permit) {
            let clean = match &self.socket.statements {
                Some(cache) => reset_preserving_statements(&mut self.socket.stream, cache),
                None => reset(&mut self.socket.stream),
            };
            if clean.is_ok() {
                permit.idle = Some(self.socket);
            }
        } else {
            terminate(&mut self.socket.stream);
        }
    }
}

fn probe(stream: &mut (impl Read + Write)) -> Result<(), Error> {
    stream
        .write_all(b"S\0\0\0\x04")
        .map_err(|_| Error::Unavailable)?;
    let (tag, body) = read_message(stream)?;
    if tag == b'Z' && verified::ready_state(&body, b'I') {
        Ok(())
    } else {
        Err(Error::Protocol)
    }
}

fn reset(stream: &mut (impl Read + Write)) -> Result<(), Error> {
    let cycle = Cycle {
        command: Some(b"DISCARD ALL\0"),
        ..AUTOCOMMIT
    };
    exchange(stream, &prepare("DISCARD ALL", &[])?, cycle, 0)?;
    Ok(())
}

// Pipeline the session cleanup from DISCARD ALL, retaining only the named
// statements and their plans. Each command still has its own Sync boundary.
fn reset_preserving_statements(
    stream: &mut (impl Read + Write),
    cache: &Cache,
) -> Result<(), Error> {
    const CLEANUP: &[(&str, &[u8])] = &[
        ("CLOSE ALL", b"CLOSE CURSOR ALL\0"),
        ("SET SESSION AUTHORIZATION DEFAULT", b"SET\0"),
        ("RESET ALL", b"RESET\0"),
        ("UNLISTEN *", b"UNLISTEN\0"),
        ("SELECT pg_catalog.pg_advisory_unlock_all()", b"SELECT 1\0"),
        ("DISCARD TEMP", b"DISCARD TEMP\0"),
        ("DISCARD SEQUENCES", b"DISCARD SEQUENCES\0"),
    ];
    const INVENTORY: &str = "SELECT name, CASE WHEN NOT from_sql THEN statement END
                             FROM pg_catalog.pg_prepared_statements";
    let mut packet = Vec::new();
    for (sql, _) in CLEANUP {
        packet.extend(prepare(sql, &[])?);
    }
    packet.extend(prepare(INVENTORY, &[])?);
    stream.write_all(&packet).map_err(|_| Error::Unavailable)?;
    for &(_, tag) in CLEANUP {
        let cycle = Cycle {
            command: Some(tag),
            ..AUTOCOMMIT
        };
        let limit = usize::from(tag == b"SELECT 1\0");
        let reply = super::receive_from(stream, cycle, limit, super::Phase::Parse)?;
        if reply.rows.len() != limit {
            return Err(Error::Protocol);
        }
    }
    let reply = super::receive_from(stream, AUTOCOMMIT, cache.capacity(), super::Phase::Parse)?;
    if reply.tag != format!("SELECT {}\0", reply.rows.len()).as_bytes()
        || !cache.matches_inventory(&reply.rows)
    {
        return Err(Error::Protocol);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{LocalRepo, QueryLog, QueryOutcome};
    use super::*;
    use std::thread;

    #[test]
    fn pooled_statements_require_a_pool_and_a_bounded_capacity() {
        let db = LocalRepo::new(1, "pack", "reader").unwrap();
        assert!(matches!(
            db.with_pooled_statement_cache(1),
            Err(Error::InvalidInput)
        ));
        let pool = db.with_pool(1, Duration::ZERO).unwrap();
        for n in [0, 65] {
            assert!(matches!(
                pool.with_pooled_statement_cache(n),
                Err(Error::InvalidInput)
            ));
        }
        assert!(pool.with_pooled_statement_cache(64).is_ok());
    }

    #[test]
    fn shared_pool_bounds_checkout_and_recovers_after_connect_failure() {
        let db = LocalRepo::new(5432, "pack", "reader").unwrap();
        assert!(db.pool_stats().is_none());
        for capacity in [0, 65] {
            assert!(matches!(
                db.with_pool(capacity, Duration::ZERO),
                Err(Error::InvalidInput)
            ));
        }
        let log = QueryLog::new(1).unwrap();
        let pooled = db.with_pool(1, Duration::from_millis(5)).unwrap();
        let pool = pooled.pool.as_ref().unwrap();
        let held = pool.reserve().unwrap();
        let peer = pooled.with_query_log(&log).with_statement_cache(1).unwrap();
        let start = Instant::now();
        assert!(matches!(peer.begin(), Err(Error::PoolTimeout)));
        assert!(start.elapsed() >= Duration::from_millis(5));
        assert_eq!(log.drain().events[0].outcome, QueryOutcome::PoolTimeout);
        assert_eq!(pool.stats().timeouts, 1);
        drop(held);
        assert!(matches!(
            Connection::open(Some(pool), || Err(Error::Unavailable)),
            Err(Error::Unavailable)
        ));
        assert_eq!(pool.stats().busy, 0);
        assert_eq!(pool.stats().idle, 0);
    }

    #[test]
    fn full_queue_rejects_excess_callers_and_wakes_the_admitted_worker() {
        let options = PoolOptions::new(1, Duration::from_secs(5)).max_waiters(1);
        let db = LocalRepo::new(5432, "pack", "reader")
            .unwrap()
            .with_pool_options(options)
            .unwrap();
        let pool = db.pool.as_ref().unwrap();
        let held = pool.reserve().unwrap();
        let peer = pool.clone();
        let waiter = thread::spawn(move || peer.reserve().unwrap());
        let start = Instant::now();
        while pool.stats().waiting == 0 {
            assert!(start.elapsed() < Duration::from_secs(3));
            thread::yield_now();
        }
        let log = QueryLog::new(1).unwrap();
        let extra = db.with_query_log(&log);
        assert!(matches!(extra.begin(), Err(Error::PoolQueueFull)));
        assert_eq!(log.drain().events[0].outcome, QueryOutcome::PoolQueueFull);
        assert_eq!(pool.stats().queue_full, 1);
        assert_eq!(pool.stats().timeouts, 0);
        assert_eq!(pool.stats().waiting, 1);
        drop(held);
        let acquired = waiter.join().unwrap();
        assert_eq!(pool.stats().busy, 1);
        assert_eq!(pool.stats().waiting, 0);
        drop(acquired);
        assert_eq!(pool.stats().busy, 0);
    }

    #[test]
    fn idle_worker_stops_with_last_owner_even_with_a_long_timeout() {
        let db = LocalRepo::new(5432, "pack", "reader").unwrap();
        let options = PoolOptions::new(1, Duration::ZERO);
        assert!(matches!(
            db.with_pool_options(options.idle_timeout(Duration::ZERO)),
            Err(Error::InvalidInput)
        ));
        let pooled = db
            .with_pool_options(options.idle_timeout(Duration::from_secs(3600)))
            .unwrap();
        let state = pooled.pool.as_ref().unwrap().shared.clone();
        let peer = pooled.clone();
        drop(pooled);
        assert!(!state.lock().stopping);
        drop(peer);
        assert_eq!(Arc::strong_count(&state), 1);
    }

    #[test]
    fn incomplete_pooled_reset_retires_the_connection() {
        use super::super::tests::command;
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let pool = Pool::new(PoolOptions::new(1, Duration::ZERO)).unwrap();
        let mut conn = Connection::open(Some(&pool), || {
            Ok(Socket {
                stream: Stream::Tcp(
                    std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap(),
                ),
                backend: None,
                statements: None,
            })
        })
        .unwrap();
        let (mut server, _) = listener.accept().unwrap();
        // The first cleanup succeeded, the next never reached idle.
        server
            .write_all(&command(&[], b"CLOSE CURSOR ALL\0", b"I"))
            .unwrap();
        server.write_all(&command(&[], b"SET\0", b"T")).unwrap();
        server.shutdown(std::net::Shutdown::Write).unwrap();
        conn.configure_cache(1).unwrap();
        let mut cache = Cache::new(1);
        cache.request("SELECT 1", &[]).unwrap();
        conn.finish_transaction(&Ok(()), cache);
        assert_eq!(pool.stats().idle, 0);
        assert_eq!(pool.stats().busy, 0);
    }

    #[test]
    fn cleanup_requires_exact_discard_tag_and_idle_confirmation() {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let pool = Pool::new(PoolOptions::new(1, Duration::ZERO)).unwrap();
        for reply in [
            &b"1\0\0\0\x042\0\0\0\x04C\0\0\0\x0aRESET\0Z\0\0\0\x05I"[..],
            &b"1\0\0\0\x042\0\0\0\x04C\0\0\0\x10DISCARD ALL\0Z\0\0\0\x05T"[..],
        ] {
            let conn = Connection::open(Some(&pool), || {
                Ok(Socket {
                    stream: Stream::Tcp(
                        std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap(),
                    ),
                    backend: None,
                    statements: None,
                })
            })
            .unwrap();
            let (mut server, _) = listener.accept().unwrap();
            server.write_all(reply).unwrap();
            server.shutdown(std::net::Shutdown::Write).unwrap();
            conn.finish(&Ok(()));
            assert_eq!(pool.stats().idle, 0);
            assert_eq!(pool.stats().busy, 0);
        }
    }
}
