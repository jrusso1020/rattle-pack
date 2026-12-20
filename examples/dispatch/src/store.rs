//! The application joins typed models to a particular storage adapter.
use crate::input::{valid_priority, valid_status, Filters, Move, NewTicket};
use pack_model::database::{Database, Session, TransactionError};
use pack_model::{BelongsTo, BuildError, Column, HasMany, Order, Select, Table};
use pack_model::{FieldCode, Id, Model, PageLimit, Param, Query, Row, RowError, Text};
use pack_postgres::{PgTransaction, Postgres};

#[derive(Clone)]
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

impl From<BuildError> for Problem {
    fn from(_: BuildError) -> Self {
        Self::Storage
    }
}

type ResultOf<T> = Result<T, Problem>;

fn write<M: Model>(tx: &mut PgTransaction, query: Query<'_, M>) -> ResultOf<Option<M>> {
    let mut models = tx.fetch(query).map_err(|_| Problem::Storage)?;
    Ok(models.pop())
}

// Only validated returned records may cross the commit boundary.
// An ambiguous commit is a storage failure. Never resend the write.
fn atomic<T, F: FnOnce(&mut PgTransaction) -> ResultOf<T>>(
    repo: &Postgres<'_>,
    op: F,
) -> ResultOf<T> {
    repo.transaction(op).map_err(|error| match error {
        TransactionError::Operation(problem) => problem,
        _ => Problem::Storage,
    })
}

fn limit() -> PageLimit {
    PageLimit::new(10).unwrap()
}

fn page<M: Model>(table: Table<M>, key: &'static str, after: Option<Id>) -> ResultOf<Select<M>> {
    let id = Column::<M, Id>::new(key)?;
    let mut query = Select::new(table, limit());
    if let Some(cursor) = after {
        query.gt(&id, &cursor)?;
    }
    query.order_by(&id, Order::Asc)?;
    Ok(query)
}

fn project_page(after: Option<Id>) -> ResultOf<Select<Project>> {
    page(
        Table::new("public", "projects", &["id", "name"])?,
        "id",
        after,
    )
}

fn ticket_page(filters: Filters) -> ResultOf<Select<Ticket>> {
    let table = Table::new(
        "public",
        "tickets",
        &["id", "project_id", "title", "priority", "status", "version"],
    )?;
    let mut query = page(table, "id", filters.after)?;
    if let Some(status) = filters.status {
        query.eq(&Column::new("status")?, &status)?;
    }
    if let Some(priority) = filters.priority {
        query.eq(&Column::new("priority")?, &priority)?;
    }
    Ok(query)
}

pub fn projects(repo: &Postgres<'_>, after: Option<Id>) -> ResultOf<Vec<Project>> {
    repo.all(project_page(after)?).map_err(|_| Problem::Storage)
}

pub fn create_project(repo: &Postgres<'_>, name: Text) -> ResultOf<Project> {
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

pub fn board(repo: &Postgres<'_>, project: Id, filters: Filters) -> ResultOf<Vec<Ticket>> {
    let mut query = project_page(None)?;
    query.eq(&Column::new("id")?, &project)?;
    let owner = repo
        .optional(query)
        .map_err(|_| Problem::Storage)?
        .ok_or(Problem::Missing)?;
    if owner.id != project {
        return Err(Problem::Storage);
    }
    let tickets = HasMany::new(
        |p: &Project| p.id,
        |t: &Ticket| t.project,
        Column::new("project_id")?,
    );
    repo.children(&tickets, &owner, ticket_page(filters)?)
        .map_err(|_| Problem::Storage)
}

pub struct Entry {
    pub ticket: Ticket,
    pub project: Project,
}

/// One ticket page plus a single query for all distinct project IDs on that page.
pub fn inbox(repo: &Postgres<'_>, filters: Filters) -> ResultOf<Vec<Entry>> {
    let tickets = repo
        .all(ticket_page(filters)?)
        .map_err(|_| Problem::Storage)?;
    let owners = BelongsTo::new(
        |t: &Ticket| t.project,
        |p: &Project| p.id,
        Column::new("id")?,
    );
    let links = repo
        .parents(&owners, &tickets, project_page(None)?)
        .map_err(|_| Problem::Storage)?;
    let mut entries = Vec::new();
    for (ticket, index) in tickets.into_iter().zip(links.child_to_parent) {
        entries.push(Entry {
            ticket,
            project: links.parents[index].clone(),
        });
    }
    Ok(entries)
}

pub fn find(repo: &Postgres<'_>, project: Id, id: Id) -> ResultOf<Ticket> {
    let mut query = ticket_page(Filters::default())?;
    query
        .eq(&Column::new("project_id")?, &project)?
        .eq(&Column::new("id")?, &id)?;
    let ticket = repo
        .optional(query)
        .map_err(|_| Problem::Storage)?
        .ok_or(Problem::Missing)?;
    if ticket.id != id || ticket.project != project {
        return Err(Problem::Storage);
    }
    Ok(ticket)
}

fn record(tx: &mut PgTransaction, ticket: &Ticket) -> ResultOf<()> {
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

pub fn create_ticket(repo: &Postgres<'_>, project: Id, change: NewTicket) -> ResultOf<Ticket> {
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

pub fn move_ticket(repo: &Postgres<'_>, project: Id, id: Id, change: Move) -> ResultOf<Ticket> {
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
    repo: &Postgres<'_>,
    project: Id,
    id: Id,
    after: Option<Id>,
) -> ResultOf<Vec<Activity>> {
    let ticket = find(repo, project, id)?;
    let table = Table::new("public", "activity", &["ticket_id", "version", "status"])?;
    let query = page(table, "version", after)?;
    let activity = HasMany::new(
        |t: &Ticket| t.id,
        |a: &Activity| a.ticket,
        Column::new("ticket_id")?,
    );
    repo.children(&activity, &ticket, query)
        .map_err(|_| Problem::Storage)
}
