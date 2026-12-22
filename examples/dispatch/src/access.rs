//! One sanitized event per selected HTTP response.
use pack_http::Status;
use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

pub struct AccessLog<'a, W> {
    sink: W,
    next_id: &'a AtomicU64,
}

impl<'a, W: Write> AccessLog<'a, W> {
    pub fn new(sink: W, next_id: &'a AtomicU64) -> Self {
        Self { sink, next_id }
    }

    pub fn record(&mut self, start: Instant, method: &[u8], route: &'static str, status: Status) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let method = match method {
            b"GET" => "GET",
            b"HEAD" => "HEAD",
            b"POST" => "POST",
            b"" => "unknown",
            _ => "other",
        };
        let status = match status {
            Status::Ok => 200,
            Status::Created => 201,
            Status::BadRequest => 400,
            Status::NotFound => 404,
            Status::MethodNotAllowed => 405,
            Status::Conflict => 409,
            Status::PayloadTooLarge => 413,
            Status::ExpectationFailed => 417,
            Status::RequestHeaderFieldsTooLarge => 431,
            Status::InternalServerError => 500,
        };
        // Only fixed labels and numbers reach the sink. A log failure must
        // never turn an already committed edit into an application error.
        let micros = start.elapsed().as_micros();
        let line = format!(
            "{{\"request_id\":{id},\"method\":\"{method}\",\"route\":\"{route}\",\"status\":{status},\"duration_us\":{micros}}}\n"
        );
        let _ = self.sink.write_all(line.as_bytes());
    }
}
