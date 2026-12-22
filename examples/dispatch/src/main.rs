//! A project board for isolated loopback development.
mod access;
mod input;
mod output;
mod schema;
mod store;

#[cfg(test)]
mod tests;

use access::AccessLog;
use output::{list, Json};
use pack_db::Postgres;
use pack_db::{FieldError, Id, Uuid};
use pack_http::{encode_json_response, encode_response, Request, RequestParser, Status};
use pack_http_server::RequestStream;
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener};
use std::time::Duration;
use store::{Problem, TicketKey};

enum Response {
    Json(Status, String),
    Export(Vec<u8>),
}

enum Failure {
    Invalid,
    Fields(Vec<FieldError>),
    Store(Problem),
}

impl From<Problem> for Failure {
    fn from(problem: Problem) -> Self {
        Self::Store(problem)
    }
}

impl From<Vec<FieldError>> for Failure {
    fn from(errors: Vec<FieldError>) -> Self {
        Self::Fields(errors)
    }
}

fn id(bytes: &[u8]) -> Result<Id, Failure> {
    Id::parse(bytes).ok_or(Failure::Invalid)
}

fn route(
    repo: &Postgres<'_>,
    req: &Request,
    label: &mut &'static str,
    report: &mut Option<store::WriteReport>,
) -> Result<Response, Failure> {
    let mut target = req.target.splitn(2, |b| *b == b'?');
    let path = target.next().ok_or(Failure::Invalid)?;
    let parts: Vec<&[u8]> = path.split(|b| *b == b'/').collect();
    let query = target.next();
    let get = matches!(req.method.as_slice(), b"GET" | b"HEAD");
    let post = req.method == b"POST";
    use input::Scope;
    let (scope, template) = match parts.as_slice() {
        [b"", b"projects", b"preview"] => (Scope::Preview, "/projects/preview"),
        [b"", b"projects"] => (Scope::Projects, "/projects"),
        [b"", b"projects", b"workload"] => (Scope::Cursor, "/projects/workload"),
        [b"", b"tickets"] => (Scope::Tickets, "/tickets"),
        [b"", b"projects", _, b"tickets"] => (Scope::Tickets, "/projects/:project/tickets"),
        [b"", b"projects", _, b"tickets", tail @ ..] => {
            let name = match tail {
                [_] => "/projects/:project/tickets/:ticket",
                [b"by-uuid", _] if get => "/projects/:project/tickets/by-uuid/:uuid",
                [_, b"move"] => "/projects/:project/tickets/:ticket/move",
                [_, b"events", _] => "/projects/:project/tickets/:ticket/events/:version",
                [_, b"history"] => "/projects/:project/tickets/:ticket/history",
                [_, b"export"] => "/projects/:project/tickets/:ticket/export",
                _ => "unmatched",
            };
            (Scope::Cursor, name)
        }
        _ => (Scope::Cursor, "unmatched"),
    };
    *label = template;
    if get && !req.body.is_empty() || post && query.is_some() {
        return Err(Failure::Invalid);
    }
    let filters = input::filters(query, scope).ok_or(Failure::Invalid)?;
    let after = filters.after;
    let ok = Status::Ok;
    let created = Status::Created;
    let (status, json) = match parts.as_slice() {
        [b"", b"projects"] if get => (ok, list(&store::projects(repo, after, filters.tickets)?)),
        [b"", b"projects", b"preview"] if get => {
            (ok, list(&store::previews(repo, after, filters.resume)?))
        }
        [b"", b"projects", b"workload"] if get => (ok, list(&store::workload(repo, after)?)),
        [b"", b"projects"] if post => (
            created,
            store::create_project(repo, input::project(&req.body)?)?.json(),
        ),
        [b"", b"tickets"] if get => (ok, list(&store::inbox(repo, filters)?)),
        [b"", b"projects", p, b"tickets"] if get => {
            (ok, list(&store::board(repo, id(p)?, filters)?))
        }
        [b"", b"projects", p, b"tickets"] if post => (
            created,
            store::create_ticket(report, repo, id(p)?, input::ticket(&req.body)?)?.json(),
        ),
        [b"", b"projects", p, b"tickets", t] if get => {
            if after.is_some() {
                return Err(Failure::Invalid);
            }
            (
                ok,
                store::find(repo, id(p)?, TicketKey::Internal(id(t)?))?.json(),
            )
        }
        [b"", b"projects", p, b"tickets", b"by-uuid", raw] if get => {
            if query.is_some() {
                return Err(Failure::Invalid);
            }
            let key = Uuid::parse(raw).ok_or(Failure::Invalid)?;
            (
                ok,
                store::find(repo, id(p)?, TicketKey::Public(key))?.json(),
            )
        }
        [b"", b"projects", p, b"tickets", t, b"move"] if post => (
            ok,
            store::move_ticket(report, repo, id(p)?, id(t)?, input::movement(&req.body)?)?.json(),
        ),
        [b"", b"projects", p, b"tickets", t, b"events", v] if get => {
            if query.is_some() {
                return Err(Failure::Invalid);
            }
            (ok, store::event(repo, id(p)?, id(t)?, id(v)?)?.json())
        }
        [b"", b"projects", p, b"tickets", t, b"history"] if get => {
            (ok, list(&store::history(repo, id(p)?, id(t)?, after)?))
        }
        [b"", b"projects", p, b"tickets", t, b"export"] if get => {
            let events = store::history(repo, id(p)?, id(t)?, after)?;
            return Ok(Response::Export(
                output::frames(&events).ok_or(Problem::Storage)?,
            ));
        }
        _ => return Err(Failure::Store(Problem::Missing)),
    };
    Ok(Response::Json(status, json))
}

fn fail(failure: Failure) -> Response {
    let (status, code) = match failure {
        Failure::Invalid => (Status::BadRequest, "invalid_request"),
        Failure::Fields(fields) => {
            return Response::Json(
                Status::BadRequest,
                format!("{{\"errors\":{}}}", list(&fields)),
            )
        }
        Failure::Store(Problem::Field(error)) => {
            return Response::Json(
                Status::Conflict,
                format!("{{\"errors\":{}}}", list(&[error])),
            )
        }
        Failure::Store(Problem::Missing) => (Status::NotFound, "not_found"),
        Failure::Store(Problem::Conflict) => (Status::Conflict, "conflict"),
        Failure::Store(Problem::Storage) => (Status::InternalServerError, "storage_failure"),
    };
    Response::Json(status, format!("{{\"error\":\"{code}\"}}"))
}

fn serve(
    mut stream: RequestStream,
    repo: &Postgres<'_>,
    log: &mut AccessLog<impl Write>,
) -> std::io::Result<()> {
    let mut parser = RequestParser::new(8192, 1024);
    let mut buf = [0; 4096];
    let mut count = 0;
    let mut started = None;
    loop {
        let size = match stream.read(&mut buf) {
            Ok(0) => {
                if parser.finish().is_err() {
                    if let Some(start) = started {
                        log.record(start, b"", "unparsed", Status::BadRequest, None);
                    }
                    stream.write_all(&encode_response(Status::BadRequest, b"", true, false))?;
                }
                return Ok(());
            }
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        let mut rest = &buf[..size];
        while !rest.is_empty() {
            let start = *started.get_or_insert_with(std::time::Instant::now);
            let (used, next) = match parser.push(rest) {
                Ok(pair) => pair,
                Err(error) => {
                    log.record(start, b"", "unparsed", error.status(), None);
                    return stream.write_all(&encode_response(error.status(), b"", true, false));
                }
            };
            if used == 0 {
                return Ok(());
            }
            rest = &rest[used..];
            if let Some(request) = next {
                stream.check_deadline()?;
                count += 1;
                let head = request.method == b"HEAD";
                let mut close = request.close || count >= 16;
                let mut label = "unmatched";
                let mut report = None;
                let result = route(repo, &request, &mut label, &mut report).unwrap_or_else(fail);
                let status = match &result {
                    Response::Json(status, _) => *status,
                    Response::Export(_) => Status::Ok,
                };
                log.record(start, &request.method, label, status, report);
                started = None;
                let wire = match result {
                    Response::Json(status, json) => {
                        close |= status == Status::InternalServerError;
                        encode_json_response(status, json.as_bytes(), close, head)
                    }
                    Response::Export(body) => encode_response(Status::Ok, &body, close, head),
                };
                stream.write_all(&wire)?;
                stream.flush()?;
                if close {
                    return Ok(());
                }
                stream.next_request();
            }
        }
    }
}

#[cfg(feature = "rust-compat")]
fn main() -> std::process::ExitCode {
    std::process::ExitCode::from(run())
}

#[cfg(not(feature = "rust-compat"))]
fn main() -> u8 {
    run()
}

fn run() -> u8 {
    let mut args = std::env::args().skip(1);
    if let Some(flag) = args.next() {
        if flag == "--request-timeout-ms" {
            let Some(ms) = args.next().and_then(|s| s.parse::<u64>().ok()) else {
                return 2;
            };
            if ms == 0 || args.next().is_some() {
                return 2;
            }
            serve_local(Some(Duration::from_millis(ms)));
            return 0;
        }
        let mode = match flag.as_str() {
            "--migration-status" => schema::Mode::Status,
            "--schema-snapshot" => schema::Mode::Snapshot,
            "--schema-export" => schema::Mode::Export,
            "--migrate" => schema::Mode::Apply,
            "--migrate-to" | "--revert-to" => {
                let Some(version) = args.next().and_then(|s| s.parse::<usize>().ok()) else {
                    return 2;
                };
                if flag == "--revert-to" {
                    schema::Mode::RevertTo(version)
                } else {
                    schema::Mode::Through(version)
                }
            }
            _ => return 2,
        };
        if args.next().is_some() {
            return 2;
        }
        return schema::run(mode);
    }
    serve_local(None);
    0
}

fn serve_local(request_timeout: Option<Duration>) {
    let repo = Postgres::new(5432, "pack", "dispatch_app").unwrap();
    let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8080);
    let listener = TcpListener::bind(addr).expect("could not bind loopback");
    let mut log = AccessLog::new(std::io::stderr());
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                if let Ok(io) = RequestStream::new(stream, Duration::from_secs(5), request_timeout)
                {
                    let _ = serve(io, &repo, &mut log);
                }
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
}
