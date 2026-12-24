//! Only the current checkout can make a backend available for cancellation.
use super::{Backend, Error};
use std::io::{Read, Write};
use std::sync::{Arc, Mutex, MutexGuard};

enum State {
    Idle,
    Running(Backend),
    Requested,
}

/// Cloneable permission to interrupt a standalone call or one transaction.
/// Obtain it via [super::LocalRepo::with_cancel_listener] or
/// [super::Transaction::cancel_token].
#[derive(Clone)]
pub struct CancelToken(Arc<Mutex<State>>);

impl CancelToken {
    pub(super) fn new() -> Self {
        Self(Arc::new(Mutex::new(State::Idle)))
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    /// Request cancellation from another thread. Returns false while idle,
    /// after the checkout ends, or after another caller has requested it.
    /// True means the separate request completed. Only the original query can
    /// report [Error::QueryCanceled]. An attempt retires the connection and
    /// requires rollback of any open transaction. An autocommit statement
    /// may already have committed. Never retry based on this return value.
    pub fn cancel_query(&self) -> Result<bool, Error> {
        // Hold only this token's lock through the bounded exchange. The
        // operation cannot move on to rollback while delivery is in flight.
        let mut state = self.lock();
        let State::Running(backend) = &*state else {
            return Ok(false);
        };
        let backend = backend.clone();
        *state = State::Requested;
        let mut stream = backend.endpoint.open()?;
        // Protocol 3.0 CancelRequest, length 16, code 80877102, PID and key.
        let mut packet = [0u8; 16];
        packet[..8].copy_from_slice(b"\0\0\0\x10\x04\xd2\x16\x2e");
        packet[8..].copy_from_slice(&backend.key);
        stream.write_all(&packet).map_err(|_| Error::Unavailable)?;
        match stream.read(&mut [0]) {
            Ok(0) => Ok(true),
            Ok(_) => Err(Error::Protocol),
            Err(_) => Err(Error::Unavailable),
        }
    }

    pub(super) fn requested(&self) -> bool {
        matches!(*self.lock(), State::Requested)
    }

    pub(super) fn activate(&self, backend: Backend) -> Result<Active<'_>, Error> {
        let mut state = self.lock();
        if !matches!(*state, State::Idle) {
            return Err(Error::TransactionAborted);
        }
        *state = State::Running(backend);
        Ok(Active(self))
    }
}

// Also revoke access if a streaming visitor unwinds.
pub(super) struct Active<'a>(&'a CancelToken);

impl Drop for Active<'_> {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        if matches!(*state, State::Running(_)) {
            *state = State::Idle;
        }
    }
}
