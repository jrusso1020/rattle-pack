//! One HTTP decision per request, plus correlated ticket write observations.
use crate::store::WriteReport;
use pack_http::Status;
use pack_log::{Field, Format, Level, Logger};
use std::io::Write;
use std::time::Instant;

pub struct AccessLog<W> {
    sink: W,
    next_id: u64,
    origin: Instant,
    failed: u64,
}

impl<W: Write> AccessLog<W> {
    pub fn new(sink: W) -> Self {
        Self {
            sink,
            next_id: 1,
            origin: Instant::now(),
            failed: 0,
        }
    }

    pub fn record(
        &mut self,
        start: Instant,
        method: &[u8],
        route: &'static str,
        status: Status,
        report: Option<WriteReport>,
    ) {
        let id = self.next_id;
        self.next_id = id.wrapping_add(1);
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
            Status::Unauthorized => 401,
            Status::Forbidden => 403,
            Status::NotFound => 404,
            Status::MethodNotAllowed => 405,
            Status::Conflict => 409,
            Status::PayloadTooLarge => 413,
            Status::UnsupportedMediaType => 415,
            Status::UnprocessableContent => 422,
            Status::ExpectationFailed => 417,
            Status::RequestHeaderFieldsTooLarge => 431,
            Status::InternalServerError => 500,
            Status::ServiceUnavailable => 503,
        };
        let duration = start.elapsed().as_micros() as u64;
        let time = self.origin.elapsed().as_micros() as u64;
        let context = [Field::Uint("request_id", id)];
        let log = Logger::new(Level::Info, Format::Json, "http").with(&context);
        let level = if status >= 500 {
            Level::Error
        } else if status >= 400 {
            Level::Warn
        } else {
            Level::Info
        };
        if let Some(write) = report {
            self.emit(
                log.component("postgres"),
                level,
                time,
                "transaction",
                &[
                    Field::Str("outcome", write.outcome),
                    Field::Str("step", write.step),
                    Field::Uint("duration_us", write.duration_us),
                ],
            );
            self.emit(
                log.component("dispatch"),
                level,
                time,
                write.operation,
                &[Field::Bool("accepted", status < 400)],
            );
        }
        self.emit(
            log,
            level,
            time,
            "response",
            &[
                Field::Str("method", method),
                Field::Str("route", route),
                Field::Uint("status", status),
                Field::Uint("duration_us", duration),
            ],
        );
    }

    fn emit(
        &mut self,
        log: Logger<'_>,
        level: Level,
        time: u64,
        message: &str,
        fields: &[Field<'_>],
    ) {
        // An edit may already be committed. Never retry it or change its response.
        if log
            .log(&mut self.sink, level, time, message, fields)
            .is_err()
        {
            self.failed = self.failed.saturating_add(1);
        }
    }
}
