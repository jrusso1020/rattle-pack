use super::*;
use pack_check::{check, Config};
use pack_db::{Model, Timestamp};
use pack_frame::Decoder;
use pack_iotest::{ReadStep, ScriptedReader};

#[test]
fn database_fields_cannot_be_assigned_or_reparented() -> Result<(), pack_db::BuildError> {
    use pack_db::BuildError::ReadOnly;
    let id = pack_db::Id::new(1).unwrap();
    assert_eq!(
        store::Project::insert()?
            .set(store::Project::id()?, &id)
            .err(),
        Some(ReadOnly { column: "id" })
    );
    let ticket = store::Ticket::update(store::Ticket::id()?, &id)?;
    assert_eq!(
        ticket.set(store::Ticket::project()?, &id).err(),
        Some(ReadOnly {
            column: "project_id"
        })
    );
    assert_eq!(
        store::Activity::insert()?
            .set_null(store::Activity::occurred_at()?)
            .err(),
        Some(ReadOnly {
            column: "occurred_at"
        })
    );
    Ok(())
}

#[test]
fn writable_fields_are_explicit_and_decoded_once() {
    let ticket = input::ticket(b"title=Calibrate+%22N%22%26%2B%2520&priority=high")
        .ok()
        .unwrap();
    assert_eq!(ticket.title.as_bytes(), b"Calibrate \"N\"&+%20");
    for form in [
        "title=t&priority=high&id=7",
        "title=t&priority=high&project_id=3",
        "title=t&priority=high&public_id=00112233-4455-6677-8899-aabbccddeeff",
        "title=t&title=t&priority=high",
        "title=t&priority=low",
        "title=%&priority=high",
        "title=%2&priority=high",
        "title=%xy&priority=high",
        "title=%00&priority=high",
        "title=t&priority=high&status=done",
    ] {
        assert!(input::ticket(form.as_bytes()).is_err());
    }
    let errors = input::ticket(b"title=+&priority=").err().unwrap();
    assert_eq!(errors.len(), 2);
    assert_eq!(errors[0].field, "title");
    assert_eq!(errors[1].field, "priority");
    assert!(input::project(b"name=a&name=b").is_err());
    assert!(input::movement(b"version=01&status=doing").is_err());
}

#[test]
fn json_move_preserves_types_and_rejects_ambiguous_fields() {
    let valid =
        input::movement(br#"  {"status":"do\u0069ng","version":9007199254740993}"#).unwrap();
    assert_eq!(valid.version.get(), 9007199254740993);
    assert_eq!(valid.status, store::TicketStatus::InProgress);

    for (body, field) in [
        (r#"{"version":1,"status":"open"} trailing"#, "json"),
        (r#"{"version":1,"status":"done","id":7}"#, "json"),
        (r#"{"version":2,"vers\u0069on":1,"status":"doing"}"#, "json"),
        (r#"{"version":0,"status":"done"}"#, "version"),
        (r#"{"version":1.5,"status":"done"}"#, "version"),
        (r#"{"version":1}"#, "status"),
        (r#"{"version":1,"status":null}"#, "status"),
        (r#"{"version":1,"status":"Doing"}"#, "status"),
    ] {
        assert_eq!(
            input::movement(body.as_bytes()).err().unwrap()[0].field,
            field
        );
    }
}

#[test]
fn row_shape_and_json_escaping() {
    let id = Some(b"1".to_vec());
    assert!(store::Project::from_row(&[id.clone(), None]).is_err());
    assert!(store::Ticket::from_row(std::slice::from_ref(&id)).is_err());
    assert!(
        store::Activity::from_row(&[id.clone(), id.clone(), Some(b"lost".to_vec()), None]).is_err()
    );
    assert!(store::Activity::from_row(&[
        id.clone(),
        id.clone(),
        Some(b"open".to_vec()),
        Some(b"bad time".to_vec())
    ])
    .is_err());
    let project = store::Project::from_row(&[id, Some(b"A\\\"B".to_vec())]).unwrap();
    assert_eq!(project.json(), r#"{"id":1,"name":"A\\\"B"}"#);
}

#[test]
fn seeded_history_survives_short_reads_and_interruptions() {
    check(
        Config {
            seed: 7001,
            cases: 128,
            max_len: 10,
            max_shrink_attempts: 128,
        },
        |data| {
            let mut events = Vec::new();
            let mut steps = Vec::new();
            for (index, &value) in data.iter().enumerate() {
                let states = store::TicketStatus::VALUES;
                let status = states[usize::from(value) % states.len()];
                events.push(store::Activity {
                    ticket: Id::new(9).unwrap(),
                    occurred_at: if index % 2 == 0 {
                        Timestamp::from_unix_micros(index as i64)
                    } else {
                        None
                    },
                    version: Id::new(index as i64 + 1).unwrap(),
                    status,
                });
                steps.push(ReadStep::Error(ErrorKind::Interrupted));
                steps.push(ReadStep::Limit(1 + value as usize % 11));
            }
            let Some(wire) = output::frames(&events) else {
                return false;
            };
            let mut reader = ScriptedReader::new(&wire, &steps);
            let mut decoder = Decoder::new(128);
            let mut decoded = Vec::new();
            let mut buf = [0; 13];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if decoder.push(&buf[..n], &mut decoded).is_err() {
                            return false;
                        }
                    }
                    Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                    Err(_) => return false,
                }
            }
            decoder.finish().is_ok()
                && decoded.len() == events.len()
                && events
                    .iter()
                    .zip(decoded)
                    .all(|(event, bytes)| event.json().as_bytes() == bytes)
        },
    )
    .unwrap();
}

#[test]
fn ticket_filters_are_closed_and_scoped() {
    use input::Scope;
    let filters = input::filters(
        Some(b"priority=high&after=12&status=doing&q=Test+%25_!&view=focus"),
        Scope::Tickets,
    )
    .unwrap();
    assert!(filters.focus);
    assert!(!input::filters(None, Scope::Tickets).unwrap().focus);
    assert_eq!(filters.after.unwrap().get(), 12);
    assert_eq!(filters.title_contains.unwrap().as_bytes(), b"Test %_!");
    assert_eq!(filters.status, Some(store::TicketStatus::InProgress));
    assert_eq!(filters.priority, Some(store::Priority::High));
    for bad in [
        "",
        "after=01",
        "view=",
        "view=other",
        "view=focus&view=focus",
        "q=one&q=two",
        "q=%",
        "q=+",
        "q=%00",
        "q=",
        "status=open&status=done",
        "status=closed",
        "priority=low",
        "after=1&after=2",
        "project_id=4",
        "priority=high&",
    ] {
        assert!(input::filters(Some(bad.as_bytes()), Scope::Tickets).is_none());
    }
    assert!(input::filters(Some(b"status=open"), Scope::Cursor).is_none());
    assert!(input::filters(Some(b"q=search"), Scope::Cursor).is_none());
    assert!(input::filters(Some(b"view=focus"), Scope::Cursor).is_none());
}

#[test]
fn ticket_projection_keeps_source_names_and_domain_errors() {
    use pack_db::{FieldCode, RowError};
    assert_eq!(
        store::Ticket::COLUMNS,
        &[
            "id",
            "project_id",
            "title",
            "priority",
            "status",
            "version",
            "public_id"
        ]
    );
    assert_eq!(
        store::Activity::COLUMNS,
        &["ticket_id", "version", "status", "occurred_at"]
    );
    let mut fields = [
        "7",
        "3",
        "Hello",
        "high",
        "open",
        "2",
        "00112233-4455-6677-8899-AABBCCDDEEFF",
    ]
    .map(|s| Some(s.as_bytes().to_vec()));
    let ticket = store::Ticket::from_row(&fields).unwrap();
    assert_eq!(ticket.project.get(), 3);
    assert_eq!(ticket.version.get(), 2);
    assert_eq!(ticket.status, store::TicketStatus::Open);
    assert_eq!(ticket.priority, store::Priority::High);
    assert!(ticket
        .json()
        .contains(r#""public_id":"00112233-4455-6677-8899-aabbccddeeff""#));
    for (column, bad) in [(4, "lost"), (3, "low")] {
        fields[column] = Some(bad.as_bytes().to_vec());
        assert_eq!(
            store::Ticket::from_row(&fields).err(),
            Some(RowError::Invalid {
                column,
                code: FieldCode::NotIncluded
            })
        );
    }
}

#[test]
fn full_width_activity_and_legacy_rows_fit_the_frame() {
    let key = Id::new(i64::MAX).unwrap();
    let mut event = store::Activity {
        ticket: key,
        version: key,
        status: store::TicketStatus::InProgress,
        occurred_at: Timestamp::from_unix_micros(-1),
    };
    assert!(event
        .json()
        .contains(r#""occurred_at":"1969-12-31T23:59:59.999999Z""#));
    assert!(output::frames(std::slice::from_ref(&event)).is_some());
    event.occurred_at = None;
    assert!(event.json().contains(r#""occurred_at":null"#));
}

#[test]
fn project_filters_accept_only_project_scoped_conditions() {
    use input::{filters, Scope, TicketFilter};
    let parsed = filters(Some(b"tickets=ever_done&after=2"), Scope::Projects).unwrap();
    assert_eq!(parsed.tickets, Some(TicketFilter::EverDone));
    assert_eq!(parsed.after.unwrap().get(), 2);
    assert!(filters(Some(b"tickets=any"), Scope::Tickets).is_none());
    assert!(filters(Some(b"tickets=focus"), Scope::Cursor).is_none());
    for bad in [
        "tickets=any&tickets=none",
        "tickets=",
        "tickets=unknown",
        "tickets=none&view=focus",
    ] {
        assert!(filters(Some(bad.as_bytes()), Scope::Projects).is_none());
    }
}

#[test]
fn log_failure_consumes_an_id_and_unknown_method_is_redacted() {
    use pack_iotest::{ScriptedWriter, WriteStep};

    let steps = [WriteStep::Error(ErrorKind::BrokenPipe)];
    let mut sink = ScriptedWriter::new(&steps);
    use std::time::Instant;
    let mut log = AccessLog::new(&mut sink);
    log.record(Instant::now(), b"POST", "/projects", Status::Created, None);
    log.record(
        Instant::now(),
        b"PRIVATE",
        "unmatched",
        Status::NotFound,
        None,
    );
    let line = std::str::from_utf8(sink.written()).unwrap();
    assert!(line.contains(r#""request_id":2,"method":"other""#));
    assert!(!line.contains("PRIVATE"));
}
