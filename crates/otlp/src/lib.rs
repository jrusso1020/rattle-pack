//! Opt-in, bounded OTLP/HTTP JSON traces. Only Worker performs network I/O.
use pack_https_client::{Cancellation, Client, HttpsClient, Kind, Limits, Origin};
pub use pack_telemetry::Context;
use std::fmt::Write;
use std::net::IpAddr;
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::time::Duration;

#[derive(Clone, Copy, Debug)]
pub enum Operation {
    HttpServer,
    HttpClient,
    Database,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recorded {
    Queued,
    Unsampled,
    Invalid,
    Full,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Limits,
    Origin,
    Trust,
    Credential,
    Render,
    Certificate,
    Timeout,
    Transport,
    Status(u16),
    Unconfirmed,
}

/// Explicit admission and per-HTTPS-exchange bounds.
#[derive(Clone, Copy, Debug)]
pub struct Bounds {
    pub capacity: usize,
    pub batch: usize,
    pub timeout: Duration,
}

struct Span {
    context: Context,
    parent: Option<Context>,
    operation: Operation,
    start: u64,
    end: u64,
    failed: bool,
}

#[derive(Clone)]
pub struct Recorder(SyncSender<Span>);

impl Recorder {
    /// Record a completed span. Times are Unix nanoseconds. No waiting for capacity.
    pub fn record(
        &self,
        context: &Context,
        parent: Option<&Context>,
        operation: Operation,
        start: u64,
        end: u64,
        failed: bool,
    ) -> Recorded {
        if !context.sampled() {
            return Recorded::Unsampled;
        }
        if start == 0
            || end < start
            || parent.is_some_and(|p| {
                p.trace_id() != context.trace_id() || p.span_id() == context.span_id()
            })
        {
            return Recorded::Invalid;
        }
        match self.0.try_send(Span {
            context: context.clone(),
            parent: parent.cloned(),
            operation,
            start,
            end,
            failed,
        }) {
            Ok(()) => Recorded::Queued,
            Err(TrySendError::Full(_)) => Recorded::Full,
            Err(TrySendError::Disconnected(_)) => Recorded::Closed,
        }
    }
}

pub struct Worker {
    queue: Receiver<Span>,
    batch: usize,
    http: Client,
    tls: HttpsClient,
    origin: Origin,
    authorization: Option<Vec<u8>>,
}

/// Configure one trusted origin and authorized IP. Load roots locally, without dialing.
pub fn exporter(
    origin: &str,
    ip: IpAddr,
    roots: &str,
    bearer: Option<&str>,
    bounds: Bounds,
) -> Result<(Recorder, Worker), Error> {
    if !(1..=4096).contains(&bounds.capacity)
        || !(1..=128).contains(&bounds.batch)
        || bounds.batch > bounds.capacity
        || bounds.timeout < Duration::from_millis(1)
        || bounds.timeout > Duration::from_secs(30)
    {
        return Err(Error::Limits);
    }
    let origin = Origin::new(origin.as_bytes(), &[ip], 0).map_err(|_| Error::Origin)?;
    let authorization = match bearer {
        None => None,
        Some(token) => {
            if token.is_empty() || token.len() > 1024 {
                return Err(Error::Credential);
            }
            let raw = token.trim_end_matches('=');
            if raw.is_empty()
                || !raw
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-._~+/".contains(&b))
            {
                return Err(Error::Credential);
            }
            Some(format!("Bearer {token}").into_bytes())
        }
    };
    let http = Client::new(Limits {
        max_in_flight: 1,
        timeout: bounds.timeout,
        connect_timeout: bounds.timeout,
        io_timeout: bounds.timeout,
        ..Limits::default()
    })
    .map_err(|_| Error::Limits)?;
    let tls = HttpsClient::new(http.clone(), roots).map_err(|_| Error::Trust)?;
    let (send, queue) = sync_channel(bounds.capacity);
    Ok((
        Recorder(send),
        Worker {
            queue,
            batch: bounds.batch,
            http,
            tls,
            origin,
            authorization,
        },
    ))
}

/// Failed batches are consumed. Delivery may be uncertain even on timeout.
#[derive(Debug, PartialEq, Eq)]
pub struct Failure {
    pub spans: usize,
    pub error: Error,
}

impl Worker {
    /// Send at most one batch. Returns zero immediately when empty. No retry on error.
    pub fn flush(&mut self) -> Result<usize, Failure> {
        let mut spans = 0;
        let mut json = String::from(
            r#"{"resourceSpans":[{"scopeSpans":[{"scope":{"name":"pack_otlp"},"spans":["#,
        );
        for span in self.queue.try_iter().take(self.batch) {
            if spans != 0 {
                json.push(',');
            }
            spans += 1;
            render(&mut json, &span).map_err(|_| Failure {
                spans,
                error: Error::Render,
            })?;
        }
        if spans == 0 {
            return Ok(0);
        }
        json.push_str("]}]}]}");
        self.post(json.as_bytes())
            .map_err(|error| Failure { spans, error })?;
        Ok(spans)
    }

    fn post(&self, json: &[u8]) -> Result<(), Error> {
        let mut request = self
            .http
            .post_json(b"/v1/traces", json)
            .map_err(|_| Error::Render)?;
        if let Some(value) = &self.authorization {
            request
                .header(b"Authorization", value)
                .map_err(|_| Error::Render)?;
        }
        let response = self
            .tls
            .send(&self.origin, &request, &Cancellation::default())
            .map_err(|e| match e.kind {
                Kind::Timeout => Error::Timeout,
                Kind::Certificate => Error::Certificate,
                _ => Error::Transport,
            })?;
        if response.status != 200 {
            return Err(Error::Status(response.status));
        }
        let types = response.header_values(b"content-type");
        if types.len() != 1
            || !types[0].eq_ignore_ascii_case(b"application/json")
            || !empty_ack(&response.body)
        {
            return Err(Error::Unconfirmed);
        }
        Ok(())
    }
}

// OTLP treats an empty partial_success message as full success. Match
// tokens separately so whitespace inside a quoted key never changes its meaning.
fn empty_ack(body: &[u8]) -> bool {
    fn skip(mut bytes: &[u8]) -> &[u8] {
        while matches!(bytes.first(), Some(b' ' | b'\r' | b'\n' | b'\t')) {
            bytes = &bytes[1..];
        }
        bytes
    }
    let Some(rest) = skip(body).strip_prefix(b"{") else {
        return false;
    };
    let mut rest = skip(rest);
    if let Some(after_key) = rest.strip_prefix(br#""partialSuccess""#) {
        rest = skip(after_key);
        for token in [b":", b"{", b"}"] {
            let Some(next) = rest.strip_prefix(token) else {
                return false;
            };
            rest = skip(next);
        }
    }
    rest.strip_prefix(b"}")
        .is_some_and(|tail| skip(tail).is_empty())
}

fn render(out: &mut String, span: &Span) -> std::fmt::Result {
    let (name, kind) = match span.operation {
        Operation::HttpServer => ("http.server", 2),
        Operation::HttpClient => ("http.client", 3),
        Operation::Database => ("db.client", 3),
    };
    // All strings are fixed literals or validated lowercase hex from Context.
    write!(
        out,
        r#"{{"traceId":"{}","spanId":"{}","#,
        span.context.trace_id(),
        span.context.span_id()
    )?;
    if let Some(parent) = &span.parent {
        write!(out, r#""parentSpanId":"{}","#, parent.span_id())?;
    }
    write!(
        out,
        r#""name":"{name}","kind":{kind},"flags":1,"startTimeUnixNano":"{}","endTimeUnixNano":"{}""#,
        span.start, span.end
    )?;
    if span.failed {
        out.push_str(r#","status":{"code":2}"#);
    }
    out.push('}');
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acknowledgments_require_a_single_empty_message() {
        assert!(empty_ack(br#" { "partialSuccess" : { } } "#));
        for invalid in [
            r#"{"partial Success":{}}"#,
            r#"{"partialSuccess":{"errorMessage":"warning"}}"#,
            r#"{"partialSuccess":{},"partialSuccess":{}}"#,
            r#"{"partialSuccess":{}"#,
            "{}{}",
        ] {
            assert!(!empty_ack(invalid.as_bytes()));
        }
    }

    #[test]
    fn invalid_configuration_fails_before_loading_roots() {
        let bounds = Bounds {
            capacity: 2,
            batch: 2,
            timeout: Duration::from_secs(1),
        };
        let check = |origin, bearer, limits| {
            exporter(origin, "127.0.0.1".parse().unwrap(), "", bearer, limits).err()
        };
        let origin = "https://collector.test";
        assert_eq!(
            check("http://collector.test", None, bounds),
            Some(Error::Origin)
        );
        assert_eq!(
            check(origin, Some("a\r\nX: b"), bounds),
            Some(Error::Credential)
        );
        assert_eq!(
            check(origin, None, Bounds { batch: 3, ..bounds }),
            Some(Error::Limits)
        );
        assert_eq!(check(origin, None, bounds), Some(Error::Trust));
    }

    #[test]
    fn sampling_and_parent_checks_precede_queue_admission() {
        let (tx, rx) = sync_channel(1);
        let recorder = Recorder(tx);
        let root = Context::root([1; 16], [2; 8], true).unwrap();
        let other = Context::root([3; 16], [4; 8], false).unwrap();
        let record = |span: &Context, parent, end| {
            recorder.record(span, parent, Operation::Database, 10, end, false)
        };
        assert_eq!(record(&other, None, 11), Recorded::Unsampled);
        assert_eq!(record(&root, Some(&other), 11), Recorded::Invalid);
        assert_eq!(record(&root, Some(&root), 11), Recorded::Invalid);
        assert_eq!(record(&root, None, 9), Recorded::Invalid);
        assert_eq!(record(&root, None, 11), Recorded::Queued);
        drop(rx);
        assert_eq!(record(&root, None, 11), Recorded::Closed);
    }
}
