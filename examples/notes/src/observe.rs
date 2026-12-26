//! Sequential server only. One query log is drained per completed request.
use super::{route, Postgres, Request, Status, StorageError};
use pack_db::postgres::{QueryLog, QueryOutcome};
use pack_log::{Field, Format, Level, Logger};
use pack_telemetry::{Context, Http, Registry};
use std::io::Read;
use std::time::Instant;

pub struct Telemetry {
    pub metrics: Registry,
    queries: QueryLog,
    origin: Instant,
}

fn random_id() -> Option<[u8; 8]> {
    let mut id = [0; 8];
    std::fs::File::open("/dev/urandom")
        .ok()?
        .read_exact(&mut id)
        .ok()?;
    Some(id)
}

fn server(parent: Option<&Context>) -> Option<Context> {
    match parent {
        Some(remote) => remote.child(random_id()?),
        None => {
            let mut trace = [0; 16];
            std::fs::File::open("/dev/urandom")
                .ok()?
                .read_exact(&mut trace)
                .ok()?;
            Context::root(trace, random_id()?, true)
        }
    }
}

impl Telemetry {
    pub fn new() -> Option<Self> {
        Some(Self {
            metrics: Registry::new(128)?,
            queries: QueryLog::new(32)?,
            origin: Instant::now(),
        })
    }

    pub fn run(
        &mut self,
        repo: &Postgres<'_>,
        request: &Request,
    ) -> Result<(Status, Vec<u8>), StorageError> {
        let remote = Context::extract(&request.header_values(b"traceparent"));
        let http = server(remote.as_ref());
        let mut selected = "unmatched";
        let start = self.origin.elapsed().as_micros() as u64;
        let result = route(&repo.with_query_log(&self.queries), request, &mut selected);
        let end = self.origin.elapsed().as_micros() as u64;
        let status = match &result {
            Ok((Status::Ok, _)) => 200,
            Ok((Status::Created, _)) => 201,
            Ok((Status::BadRequest, _)) => 400,
            Ok((Status::NotFound, _)) => 404,
            Ok((Status::Conflict, _)) => 409,
            _ => 500,
        };
        self.metrics
            .http(Http::new(&request.method, selected, status), start, end);
        let batch = self.queries.drain();
        if batch.dropped > 0 {
            self.metrics.add("query_events_lost", batch.dropped);
        }
        let Some(span) = http else {
            self.metrics.add("entropy_errors", 1);
            return result;
        };
        if !span.sampled() {
            return result;
        }
        let fields = [Field::Str("trace_id", span.trace_id())];
        let log = Logger::new(Level::Info, Format::Json, "http").with(&fields);
        let mut sink = std::io::stderr();
        for event in batch.events {
            let Some(child) = random_id().and_then(|id| span.child(id)) else {
                self.metrics.add("entropy_errors", 1);
                continue;
            };
            let kind = format!("{:?}", event.kind);
            if log
                .component("postgres")
                .log(
                    &mut sink,
                    Level::Info,
                    end,
                    "db.span",
                    &[
                        Field::Str("span_id", child.span_id()),
                        Field::Str("parent_span_id", span.span_id()),
                        Field::Str("operation", &kind),
                        Field::Bool("success", event.outcome == QueryOutcome::Success),
                        Field::Uint("duration_us", event.elapsed.as_micros() as u64),
                    ],
                )
                .is_err()
            {
                self.metrics.add("log_errors", 1);
            }
        }
        let parent = match &remote {
            Some(ctx) => ctx.span_id(),
            None => "",
        };
        if log
            .log(
                &mut sink,
                Level::Info,
                end,
                "http.span",
                &[
                    Field::Str("span_id", span.span_id()),
                    Field::Str("parent_span_id", parent),
                    Field::Str("route", selected),
                    Field::Uint("status", status as u64),
                    Field::Uint("duration_us", end.saturating_sub(start)),
                ],
            )
            .is_err()
        {
            self.metrics.add("log_errors", 1);
        }
        result
    }
}
