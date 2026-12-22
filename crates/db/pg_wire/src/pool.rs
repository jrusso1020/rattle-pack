//! One pool belongs to a single endpoint, database and role.
use super::{exchange, prepare, read_message, terminate, verified, Cycle, Error, AUTOCOMMIT};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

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
}

#[derive(Default)]
struct State {
    busy: usize,
    waiting: usize,
    timeouts: u64,
    idle: Vec<TcpStream>,
}

pub(super) struct Pool {
    capacity: usize,
    wait: Duration,
    state: Mutex<State>,
    available: Condvar,
}

impl Pool {
    pub(super) fn new(capacity: usize, wait: Duration) -> Result<Arc<Self>, Error> {
        if !(1..=64).contains(&capacity) {
            return Err(Error::InvalidInput);
        }
        Ok(Arc::new(Self {
            capacity,
            wait,
            state: Mutex::new(State::default()),
            available: Condvar::new(),
        }))
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn stats(&self) -> PoolStats {
        let state = self.lock();
        PoolStats {
            capacity: self.capacity,
            busy: state.busy,
            idle: state.idle.len(),
            waiting: state.waiting,
            timeouts: state.timeouts,
        }
    }

    fn reserve(self: &Arc<Self>) -> Result<Permit, Error> {
        let mut state = self.lock();
        if state.busy == self.capacity {
            state.waiting += 1;
            (state, _) = self
                .available
                .wait_timeout_while(state, self.wait, |s| s.busy == self.capacity)
                .unwrap_or_else(|e| e.into_inner());
            state.waiting -= 1;
            if state.busy == self.capacity {
                state.timeouts = state.timeouts.saturating_add(1);
                return Err(Error::PoolTimeout);
            }
        }
        state.busy += 1;
        Ok(Permit {
            pool: self.clone(),
            idle: state.idle.pop(),
        })
    }
}

// No network operations under the mutex. Taking idle leaves the permit
// empty until the borrower explicitly returns a confirmed clean connection.
struct Permit {
    pool: Arc<Pool>,
    idle: Option<TcpStream>,
}

impl Drop for Permit {
    fn drop(&mut self) {
        let mut state = self.pool.lock();
        state.busy -= 1;
        if let Some(stream) = self.idle.take() {
            state.idle.push(stream);
        }
        self.pool.available.notify_one();
    }
}

pub(super) struct Connection {
    pub(super) stream: TcpStream,
    permit: Option<Permit>,
}

impl Connection {
    pub(super) fn open(
        pool: Option<&Arc<Pool>>,
        connect: impl FnOnce() -> Result<TcpStream, Error>,
    ) -> Result<Self, Error> {
        let mut permit = pool.map(Pool::reserve).transpose()?;
        let idle = permit.as_mut().and_then(|p| p.idle.take());
        // Replace a stale socket only before sending any application work.
        let stream = match idle.and_then(|mut s| probe(&mut s).ok().map(|_| s)) {
            Some(stream) => stream,
            None => connect()?,
        };
        Ok(Self { stream, permit })
    }

    // Cleanup is separate from the caller's already confirmed outcome.
    pub(super) fn finish<T>(mut self, result: &Result<T, Error>) {
        if !super::synchronized(result) {
            return;
        }
        if let (Ok(_), Some(permit)) = (result, &mut self.permit) {
            if reset(&mut self.stream).is_ok() {
                permit.idle = Some(self.stream);
            }
        } else {
            terminate(&mut self.stream);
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

#[cfg(test)]
mod tests {
    use super::super::{LocalRepo, QueryLog, QueryOutcome};
    use super::*;
    use std::thread;
    use std::time::Instant;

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
    fn returning_a_slot_wakes_a_waiting_worker() {
        let pool = Pool::new(1, Duration::from_secs(5)).unwrap();
        let held = pool.reserve().unwrap();
        let peer = pool.clone();
        let waiter = thread::spawn(move || peer.reserve().unwrap());
        let start = Instant::now();
        while pool.stats().waiting == 0 {
            assert!(start.elapsed() < Duration::from_secs(3));
            thread::yield_now();
        }
        drop(held);
        let acquired = waiter.join().unwrap();
        assert_eq!(pool.stats().busy, 1);
        assert_eq!(pool.stats().waiting, 0);
        drop(acquired);
        assert_eq!(pool.stats().busy, 0);
    }

    #[test]
    fn cleanup_requires_exact_discard_tag_and_idle_confirmation() {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let pool = Pool::new(1, Duration::ZERO).unwrap();
        for reply in [
            &b"1\0\0\0\x042\0\0\0\x04C\0\0\0\x0aRESET\0Z\0\0\0\x05I"[..],
            &b"1\0\0\0\x042\0\0\0\x04C\0\0\0\x10DISCARD ALL\0Z\0\0\0\x05T"[..],
        ] {
            let conn = Connection::open(Some(&pool), || {
                Ok(TcpStream::connect(listener.local_addr().unwrap()).unwrap())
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
