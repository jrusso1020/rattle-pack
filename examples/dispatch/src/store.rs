//! The application joins typed models to a particular storage adapter.
use crate::input::{valid_priority, valid_status, Move, NewTicket};
use pack_model::{FieldCode, Id, Model, PageLimit, Param, Query, Row, RowError, Text};
use pack_repo::{Error, LocalRepo, Transaction};

pub struct Project {
    pub id: Id,
    pub name: Text,
}

pub struct Ticket {
    pub id: Id,
    pub project: Id,
    pub title: Text,
    pub priority: Text,
    pub status: Text,
    pub version: Id,
}

pub struct Activity {
    pub ticket: Id,
    pub version: Id,
    pub status: Text,
}

impl Model for Project {
    fn from_row(fields: &[Option<Vec<u8>>]) -> Result<Self, RowError> {
        let row = Row::new(fields, 2)?;
        Ok(Self {
            id: row.id(0)?,
            name: row.text(1, 64)?,
        })
    }
}

fn status_field(row: &Row<'_>, column: usize) -> Result<Text, RowError> {
    let status = row.text(column, 5)?;
    if !valid_status(&status) {
        return Err(RowError::Invalid {
            column,
            code: FieldCode::InvalidValue,
        });
    }
    Ok(status)
}

impl Model for Ticket {
    fn from_row(fields: &[Option<Vec<u8>>]) -> Result<Self, RowError> {
        let row = Row::new(fields, 6)?;
        let priority = row.text(3, 6)?;
        if !valid_priority(&priority) {
            return Err(RowError::Invalid {
                column: 3,
                code: FieldCode::InvalidValue,
            });
        }
        Ok(Self {
            id: row.id(0)?,
            project: row.id(1)?,
            title: row.text(2, 128)?,
            priority,
            status: status_field(&row, 4)?,
            version: row.id(5)?,
        })
    }
}

impl Model for Activity {
    fn from_row(fields: &[Option<Vec<u8>>]) -> Result<Self, RowError> {
        let row = Row::new(fields, 3)?;
        Ok(Self {
            ticket: row.id(0)?,
            version: row.id(1)?,
            status: status_field(&row, 2)?,
        })
    }
}

#[derive(Debug)]
pub enum Problem {
    Missing,
    Conflict,
    Storage,
}

impl From<Error> for Problem {
    fn from(_: Error) -> Self {
        Self::Storage
    }
}

type ResultOf<T> = Result<T, Problem>;

fn read<M: Model>(repo: &LocalRepo<'_>, query: Query<'_, M>) -> ResultOf<Vec<M>> {
    query
        .fetch(|sql, params, max| repo.query_many(sql, params, max))
        .map_err(|_| Problem::Storage)
}

fn write<M: Model>(tx: &mut Transaction, query: Query<'_, M>) -> ResultOf<Option<M>> {
    let mut models = query
        .fetch(|sql, params, max| tx.query_many(sql, params, max))
        .map_err(|_| Problem::Storage)?;
    Ok(models.pop())
}

// Only validated returned records may cross the commit boundary.
// An ambiguous commit is a storage failure. Never resend the write.
fn atomic<T, F: FnOnce(&mut Transaction) -> ResultOf<T>>(
    repo: &LocalRepo<'_>,
    op: F,
) -> ResultOf<T> {
    let mut tx = repo.begin()?;
    match op(&mut tx) {
        Ok(value) => {
            tx.commit()?;
            Ok(value)
        }
        Err(problem) => {
            tx.rollback()?;
            Err(problem)
        }
    }
}

fn limit() -> PageLimit {
    PageLimit::new(10).unwrap()
}

fn cursor(after: Option<Id>) -> Param<'static> {
    match after {
        Some(id) => Param::Id(id),
        None => Param::Text(b"0"),
    }
}

pub fn projects(repo: &LocalRepo<'_>, after: Option<Id>) -> ResultOf<Vec<Project>> {
    read(
        repo,
        Query::many(
            "SELECT id, name FROM public.projects WHERE id > $1 ORDER BY id LIMIT $2",
            &[cursor(after), Param::Limit(limit())],
            limit(),
        ),
    )
}

pub fn create_project(repo: &LocalRepo<'_>, name: Text) -> ResultOf<Project> {
    atomic(repo, |tx| {
        let project: Project = write(tx, Query::one(
            "INSERT INTO public.projects (name) VALUES ($1) ON CONFLICT (name) DO NOTHING RETURNING id, name",
            &[Param::Text(name.as_bytes())],
        ))?.ok_or(Problem::Conflict)?;
        if project.name != name {
            return Err(Problem::Storage);
        }
        Ok(project)
    })
}

pub fn board(repo: &LocalRepo<'_>, project: Id, after: Option<Id>) -> ResultOf<Vec<Ticket>> {
    read::<Project>(
        repo,
        Query::one(
            "SELECT id, name FROM public.projects WHERE id = $1",
            &[Param::Id(project)],
        ),
    )?
    .pop()
    .ok_or(Problem::Missing)?;
    read(repo, Query::many(
        "SELECT id, project_id, title, priority, status, version FROM public.tickets WHERE project_id = $1 AND id > $2 ORDER BY id LIMIT $3",
        &[Param::Id(project), cursor(after), Param::Limit(limit())], limit(),
    ))
}

pub fn find(repo: &LocalRepo<'_>, project: Id, id: Id) -> ResultOf<Ticket> {
    read(repo, Query::one(
        "SELECT id, project_id, title, priority, status, version FROM public.tickets WHERE project_id = $1 AND id = $2",
        &[Param::Id(project), Param::Id(id)],
    ))?.pop().ok_or(Problem::Missing)
}

fn record(tx: &mut Transaction, ticket: &Ticket) -> ResultOf<()> {
    let event: Activity = write(tx, Query::one(
        "INSERT INTO public.activity (ticket_id, version, status) VALUES ($1, $2, $3) RETURNING ticket_id, version, status",
        &[Param::Id(ticket.id), Param::Id(ticket.version), Param::Text(ticket.status.as_bytes())],
    ))?.ok_or(Problem::Storage)?;
    if event.ticket != ticket.id || event.version != ticket.version || event.status != ticket.status
    {
        return Err(Problem::Storage);
    }
    Ok(())
}

pub fn create_ticket(repo: &LocalRepo<'_>, project: Id, change: NewTicket) -> ResultOf<Ticket> {
    atomic(repo, |tx| {
        let ticket: Ticket = write(tx, Query::one(
            "INSERT INTO public.tickets (project_id, title, priority) SELECT id, $2, $3 FROM public.projects WHERE id = $1 RETURNING id, project_id, title, priority, status, version",
            &[Param::Id(project), Param::Text(change.title.as_bytes()), Param::Text(change.priority.as_bytes())],
        ))?.ok_or(Problem::Missing)?;
        if ticket.project != project
            || ticket.title != change.title
            || ticket.priority != change.priority
            || ticket.status.as_bytes() != b"open"
            || ticket.version.get() != 1
        {
            return Err(Problem::Storage);
        }
        record(tx, &ticket)?;
        Ok(ticket)
    })
}

pub fn move_ticket(repo: &LocalRepo<'_>, project: Id, id: Id, change: Move) -> ResultOf<Ticket> {
    atomic(repo, |tx| {
        let updated: Option<Ticket> = write(tx, Query::one(
            "UPDATE public.tickets SET status = $4, version = version + 1
             WHERE project_id = $1 AND id = $2 AND version = $3
             AND ((status = 'open' AND $4 = 'doing') OR (status = 'doing' AND $4 = 'done') OR (status = 'done' AND $4 = 'open'))
             RETURNING id, project_id, title, priority, status, version",
            &[Param::Id(project), Param::Id(id), Param::Id(change.version), Param::Text(change.status.as_bytes())],
        ))?;
        let Some(ticket) = updated else {
            let existing: Option<Ticket> = write(tx, Query::one(
                "SELECT id, project_id, title, priority, status, version FROM public.tickets WHERE project_id = $1 AND id = $2",
                &[Param::Id(project), Param::Id(id)],
            ))?;
            return Err(if existing.is_some() {
                Problem::Conflict
            } else {
                Problem::Missing
            });
        };
        if ticket.id != id
            || ticket.project != project
            || ticket.status != change.status
            || change.version.get().checked_add(1) != Some(ticket.version.get())
        {
            return Err(Problem::Storage);
        }
        record(tx, &ticket)?;
        Ok(ticket)
    })
}

pub fn history(
    repo: &LocalRepo<'_>,
    project: Id,
    id: Id,
    after: Option<Id>,
) -> ResultOf<Vec<Activity>> {
    find(repo, project, id)?;
    read(repo, Query::many(
        "SELECT ticket_id, version, status FROM public.activity WHERE ticket_id = $1 AND version > $2 ORDER BY version LIMIT $3",
        &[Param::Id(id), cursor(after), Param::Limit(limit())], limit(),
    ))
}
