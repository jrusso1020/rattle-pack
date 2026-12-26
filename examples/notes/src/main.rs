//! A sequential HTTP/1.1 notes service for a disposable loopback environment.
mod migrations;
mod model;
mod observe;
mod schema;
#[cfg(feature = "sqlite")]
mod sqlite_runtime;

use model::{History, NewNote, Note, StorageError};
use pack_db::{Id, Postgres, Uuid};
use pack_http::{encode_response, Request, RequestParser, Status};
use pack_http_server::{param, Dispatcher, Handler, HandlerFn, Param, Response};
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::time::Duration;

enum HistoryView {
    Ids(History),
    Summary,
    Recent(Option<(Id, Id)>),
}

fn query_pairs(query: &[u8]) -> Option<Vec<(&[u8], &[u8])>> {
    let mut pairs = Vec::new();
    for pair in query.split(|b| *b == b'&') {
        let mut parts = pair.splitn(2, |b| *b == b'=');
        pairs.push((parts.next()?, parts.next()?));
    }
    Some(pairs)
}

fn comparison(query: &[u8]) -> Option<(Id, Id)> {
    let pairs = query_pairs(query)?;
    let params = pack_db::Params::new(&pairs, &["from", "to"]).ok()?;
    Some((
        Id::parse(params.get("from")?)?,
        Id::parse(params.get("to")?)?,
    ))
}

fn history_view(query: &[u8]) -> Option<(HistoryView, Option<Id>)> {
    let pairs = query_pairs(query)?;
    let params = pack_db::Params::new(&pairs, &["history", "after", "note", "before"]).ok()?;
    let resume = match (params.get("note"), params.get("before")) {
        (None, None) => None,
        (Some(note), Some(version)) if params.get("history")? == b"recent" => {
            Some((Id::parse(note)?, Id::parse(version)?))
        }
        _ => return None,
    };
    let history = match params.get("history")? {
        b"any" => HistoryView::Ids(History::Any),
        b"edited" => HistoryView::Ids(History::Edited),
        b"missing" => HistoryView::Ids(History::Missing),
        b"recent" => HistoryView::Recent(resume),
        b"summary" => HistoryView::Summary,
        _ => return None,
    };
    let after = match params.get("after") {
        Some(raw) => Some(Id::parse(raw)?),
        None => None,
    };
    Some((history, after))
}

fn route(
    repo: &Postgres<'_>,
    request: &Request,
    selected: &mut &'static str,
) -> Result<(Status, Vec<u8>), StorageError> {
    let path = request.target.as_slice();
    let method = request.method.as_slice();
    if method == b"POST" && path == b"/notes" {
        *selected = "/notes";
        let Some(change) = NewNote::cast(&request.body) else {
            return Ok((Status::BadRequest, Vec::new()));
        };
        let saved = Note::create(repo, change)?;
        return Ok((Status::Created, saved.id.get().to_string().into_bytes()));
    }
    if method == b"PUT" && path.starts_with(b"/notes/") {
        *selected = "/notes/:id";
        let mut parts = path[7..].splitn(2, |b| *b == b'?');
        let Some(id) = parts.next().and_then(Id::parse) else {
            return Ok((Status::NotFound, Vec::new()));
        };
        let Some(query) = parts.next() else {
            return Ok((Status::NotFound, Vec::new()));
        };
        let Some(version) = query.strip_prefix(b"version=").and_then(Id::parse) else {
            return Ok((Status::BadRequest, Vec::new()));
        };
        let Some(change) = NewNote::cast(&request.body) else {
            return Ok((Status::BadRequest, Vec::new()));
        };
        return match Note::revise(repo, id, version, change) {
            Ok(note) => Ok((Status::Ok, note.version.get().to_string().into_bytes())),
            Err(StorageError::Missing) => Ok((Status::NotFound, Vec::new())),
            Err(StorageError::Conflict) => Ok((Status::Conflict, Vec::new())),
            Err(error) => Err(error),
        };
    }
    let read = method == b"GET" || method == b"HEAD";
    if read {
        if let Some(query) = path.strip_prefix(b"/notes?") {
            *selected = "/notes";
            let Some((history, after)) = history_view(query) else {
                return Ok((Status::BadRequest, Vec::new()));
            };
            let mut body = Vec::new();
            match history {
                HistoryView::Ids(filter) => {
                    for id in Note::history_ids(repo, filter, after)? {
                        body.extend_from_slice(id.get().to_string().as_bytes());
                        body.push(b'\n');
                    }
                }
                HistoryView::Recent(resume) => {
                    for group in Note::recent_revisions(repo, after, resume)? {
                        body.extend_from_slice(group.record.get().to_string().as_bytes());
                        for version in group.children {
                            body.push(b' ');
                            body.extend_from_slice(version.get().to_string().as_bytes());
                        }
                        body.push(b'\n');
                    }
                }
                HistoryView::Summary => {
                    for (id, (count, latest)) in Note::revision_summary(repo, after)? {
                        let version = match latest {
                            Some(v) => v.get().to_string(),
                            None => String::from("-"),
                        };
                        body.extend_from_slice(
                            format!("{} {count} {version}\n", id.get()).as_bytes(),
                        );
                    }
                }
            }
            return Ok((Status::Ok, body));
        }
    }
    if read && path.starts_with(b"/notes/") {
        let mut parts = path[7..].splitn(2, |b| *b == b'?');
        if let Some(raw) = parts.next().and_then(|p| p.strip_suffix(b"/compare")) {
            *selected = "/notes/:id/compare";
            let Some(id) = Id::parse(raw) else {
                return Ok((Status::NotFound, Vec::new()));
            };
            let Some((from, to)) = parts.next().and_then(comparison) else {
                return Ok((Status::BadRequest, Vec::new()));
            };
            if let Some(pair) = Note::compare(repo, id, from, to)? {
                let mut body = Vec::new();
                for (version, text) in [from, to].iter().zip(pair.iter()) {
                    body.extend_from_slice(version.get().to_string().as_bytes());
                    if let Some(text) = text {
                        body.push(b' ');
                        body.extend_from_slice(text.as_bytes());
                    }
                    body.push(b'\n');
                }
                return Ok((Status::Ok, body));
            }
        }
    }
    let mut reads = Dispatcher::new();
    assert!(reads.route(b"GET", b"/notes/:id", HandlerFn(read_note)));
    assert!(reads.route(b"GET", b"/notes/:id/revisions", HandlerFn(read_revisions)));
    assert!(reads.route(b"GET", b"/notes/by-uuid/:key", HandlerFn(read_by_uuid)));
    assert!(reads.route(b"GET", b"/notes/:id/public-id", HandlerFn(read_identifier)));
    assert!(reads.route(b"GET", b"/notes/:id/created-at", HandlerFn(read_created_at)));
    let mut context = repo;
    let mut pattern = Vec::new();
    let result = reads.handle_selected(request, &[], &mut context, Some(&mut pattern));
    *selected = match pattern.as_slice() {
        b"/notes/:id" => "/notes/:id",
        b"/notes/:id/revisions" => "/notes/:id/revisions",
        b"/notes/by-uuid/:key" => "/notes/by-uuid/:key",
        b"/notes/:id/public-id" => "/notes/:id/public-id",
        b"/notes/:id/created-at" => "/notes/:id/created-at",
        _ => "unmatched",
    };
    if let Some(response) = result? {
        return Ok(response.into_parts());
    }
    Ok((Status::NotFound, Vec::new()))
}

fn read_by_uuid(
    _request: &Request,
    params: &[Param],
    repo: &mut &Postgres<'_>,
) -> Result<Option<Response>, StorageError> {
    let Some(key) = param(params, b"key").and_then(Uuid::parse) else {
        return Ok(None);
    };
    Ok(Note::by_public_id(repo, key)?.map(|value| Response::new(Status::Ok, value.into_bytes())))
}

fn read_identifier(
    _request: &Request,
    params: &[Param],
    repo: &mut &Postgres<'_>,
) -> Result<Option<Response>, StorageError> {
    let Some(key) = param(params, b"id").and_then(Id::parse) else {
        return Ok(None);
    };
    Ok(Note::identifier(repo, key)?
        .map(|value| Response::new(Status::Ok, value.to_string().into_bytes())))
}

fn read_created_at(
    _request: &Request,
    params: &[Param],
    repo: &mut &Postgres<'_>,
) -> Result<Option<Response>, StorageError> {
    let Some(key) = param(params, b"id").and_then(Id::parse) else {
        return Ok(None);
    };
    Ok(Note::creation_time(repo, key)?
        .map(|value| Response::new(Status::Ok, value.to_string().into_bytes())))
}

fn read_revisions(
    _request: &Request,
    params: &[Param],
    repo: &mut &Postgres<'_>,
) -> Result<Option<Response>, StorageError> {
    if let Some(id) = param(params, b"id").and_then(Id::parse) {
        if let Some(history) = Note::history(repo, id)? {
            let mut body = Vec::new();
            for entry in history {
                body.extend_from_slice(entry.version.get().to_string().as_bytes());
                body.push(b' ');
                body.extend_from_slice(entry.body.as_bytes());
                body.push(b'\n');
            }
            return Ok(Some(Response::new(Status::Ok, body)));
        }
    }
    Ok(None)
}

fn read_note(
    _request: &Request,
    params: &[Param],
    repo: &mut &Postgres<'_>,
) -> Result<Option<Response>, StorageError> {
    if let Some(id) = param(params, b"id").and_then(Id::parse) {
        if let Some(body) = Note::read_body(repo, id)? {
            return Ok(Some(Response::new(Status::Ok, body.into_bytes())));
        }
    }
    Ok(None)
}

fn serve(
    mut stream: TcpStream,
    repo: &Postgres<'_>,
    telemetry: &mut Option<observe::Telemetry>,
) -> std::io::Result<()> {
    let timeout = Duration::from_secs(5);
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    let mut parser = RequestParser::new(8192, 256);
    let mut buf = [0; 4096];
    let mut count = 0;
    loop {
        let size = match stream.read(&mut buf) {
            Ok(0) => {
                if parser.finish().is_err() {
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
            let (used, next) = match parser.push(rest) {
                Ok(pair) => pair,
                Err(error) => {
                    return stream.write_all(&encode_response(error.status(), b"", true, false));
                }
            };
            if used == 0 {
                return Ok(());
            }
            rest = &rest[used..];
            if let Some(request) = next {
                count += 1;
                let head = request.method.as_slice() == b"HEAD";
                let close = request.close || count >= 16;
                let result = if let Some(observer) = telemetry {
                    if request.method == b"GET" && request.target == b"/metrics" {
                        let metrics = Response::text(Status::Ok, &observer.metrics.prometheus());
                        stream.write_all(&metrics.encode(close, false).unwrap())?;
                        if close {
                            return Ok(());
                        }
                        continue;
                    }
                    observer.run(repo, &request)
                } else {
                    let mut selected = "unmatched";
                    route(repo, &request, &mut selected)
                };
                let (status, body) = match result {
                    Ok(reply) => reply,
                    Err(_) => {
                        return stream.write_all(&encode_response(
                            Status::InternalServerError,
                            b"",
                            true,
                            head,
                        ))
                    }
                };
                stream.write_all(&encode_response(status, &body, close, head))?;
                if close {
                    return Ok(());
                }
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
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.len() > 1 && args.iter().any(|arg| arg == "--telemetry") {
        eprintln!("Use --telemetry alone with PostgreSQL. SQLite telemetry is unsupported.");
        return 2;
    }
    #[cfg(feature = "sqlite")]
    if args.first().map(String::as_str) == Some("--sqlite") {
        if args.len() != 2 || args[1].starts_with("--") {
            eprintln!("Usage: notes --sqlite FILE");
            return 2;
        }
        return sqlite_runtime::run();
    }
    let enabled = args.len() == 1 && args[0] == "--telemetry";
    if !enabled && !args.is_empty() {
        return schema::run(&args);
    }
    serve_local(enabled);
    0
}

fn serve_local(enabled: bool) {
    let mut telemetry = if enabled {
        observe::Telemetry::new()
    } else {
        None
    };
    let repo = Postgres::new(5432, "pack", "pack_app")
        .unwrap()
        .with_pool(1, Duration::ZERO)
        .unwrap();
    let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8080);
    let listener = TcpListener::bind(addr).expect("could not bind loopback");
    println!("Ready on 127.0.0.1:8080");
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                let _ = serve(stream, &repo, &mut telemetry);
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
}
