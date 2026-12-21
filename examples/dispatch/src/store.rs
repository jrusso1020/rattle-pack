//! The application joins typed models to a particular storage adapter.
use crate::input::{Filters, Move, NewTicket};
use pack_db::postgres::{Error, PgTransaction};
use pack_db::validate::inclusion;
use pack_db::{
    associations, model, BuildError, Column, ConstraintKind, Database, FieldError, Id, LikePattern,
    Model, Order, PageLimit, Postgres, Predicate, Select, Session, Text, TransactionError,
    WriteError, WriteSession,
};

model! {
    #[derive(Clone)]
    pub struct Project("projects") {
        pub id: Id,
        pub name: Text(64),
    }
}

const STATUSES: &[&str] = &["open", "doing", "done"];

model! {
    pub struct Ticket("tickets") {
        pub id: Id,
        pub project: Id => "project_id",
        pub title: Text(128),
        #[validate(inclusion(&["normal", "high"]))]
        pub priority: Text(6),
        #[validate(inclusion(STATUSES))]
        pub status: Text(5),
        pub version: Id,
    }
}

model! {
    pub struct Activity("activity") {
        pub ticket: Id => "ticket_id",
        pub version: Id,
        #[validate(inclusion(STATUSES))]
        pub status: Text(5),
    }
}

associations! {
    pub has_many Project::tickets(id) => Ticket::owner(project);
    pub has_many Ticket::activities(id) => Activity::parent(ticket);
}

#[derive(Debug)]
pub enum Problem {
    Missing,
    Conflict,
    Field(FieldError),
    Storage,
}

impl From<BuildError> for Problem {
    fn from(_: BuildError) -> Self {
        Self::Storage
    }
}

type ResultOf<T> = Result<T, Problem>;

impl From<WriteError<Error>> for Problem {
    fn from(error: WriteError<Error>) -> Self {
        match error {
            WriteError::Field(field) => Self::Field(field),
            _ => Self::Storage,
        }
    }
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

fn page<M: Model>(
    mut query: Select<M>,
    key: Column<M, Id>,
    after: Option<Id>,
) -> ResultOf<Select<M>> {
    if let Some(cursor) = after {
        query.gt(&key, &cursor)?;
    }
    query.order_by(&key, Order::Asc)?;
    Ok(query)
}

fn project_page(after: Option<Id>) -> ResultOf<Select<Project>> {
    page(Project::select(limit())?, Project::id()?, after)
}

impl Ticket {
    fn focus() -> ResultOf<Predicate<Self>> {
        let priority = Self::priority()?;
        let status = Self::status()?;
        let high = priority.cast(b"high").map_err(|_| Problem::Storage)?;
        let doing = status.cast(b"doing").map_err(|_| Problem::Storage)?;
        let done = status.cast(b"done").map_err(|_| Problem::Storage)?;
        let active = priority.eq(&high).or(status.eq(&doing))?;
        Ok(active.and(status.eq(&done).negate())?)
    }
}

fn ticket_page(filters: Filters) -> ResultOf<Select<Ticket>> {
    let mut query = page(Ticket::select(limit())?, Ticket::id()?, filters.after)?;
    if filters.focus {
        query.filter(Ticket::focus()?)?;
    }
    if let Some(term) = filters.title_contains {
        query.ilike(&Ticket::title()?, LikePattern::Contains(&term))?;
    }
    if let Some(status) = filters.status {
        query.eq(&Ticket::status()?, &status)?;
    }
    if let Some(priority) = filters.priority {
        query.eq(&Ticket::priority()?, &priority)?;
    }
    Ok(query)
}

pub fn projects(repo: &Postgres<'_>, after: Option<Id>) -> ResultOf<Vec<Project>> {
    repo.all(project_page(after)?).map_err(|_| Problem::Storage)
}

pub fn create_project(repo: &Postgres<'_>, name: Text) -> ResultOf<Project> {
    atomic(repo, |tx| {
        let insert = Project::insert()?
            .set(Project::name()?, &name)?
            .constraint(
                ConstraintKind::Unique,
                Project::name()?,
                "projects_name_key",
            )?;
        let project = tx.insert(insert)?.ok_or(Problem::Storage)?;
        if project.name != name {
            return Err(Problem::Storage);
        }
        Ok(project)
    })
}

pub fn board(repo: &Postgres<'_>, project: Id, filters: Filters) -> ResultOf<Vec<Ticket>> {
    let mut query = project_page(None)?;
    query.eq(&Project::id()?, &project)?;
    let owner = repo
        .optional(query)
        .map_err(|_| Problem::Storage)?
        .ok_or(Problem::Missing)?;
    if owner.id != project {
        return Err(Problem::Storage);
    }
    let tickets = Project::tickets()?;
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
    let owners = Ticket::owner()?;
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

fn ticket_by_id(project: Id, id: Id) -> ResultOf<Select<Ticket>> {
    let mut query = Ticket::select(PageLimit::new(1).unwrap())?;
    query
        .eq(&Ticket::project()?, &project)?
        .eq(&Ticket::id()?, &id)?;
    Ok(query)
}

pub fn find(repo: &Postgres<'_>, project: Id, id: Id) -> ResultOf<Ticket> {
    let query = ticket_by_id(project, id)?;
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
    let insert = Activity::insert()?
        .set(Activity::ticket()?, &ticket.id)?
        .set(Activity::version()?, &ticket.version)?
        .set(Activity::status()?, &ticket.status)?;
    let event = tx.insert(insert)?.ok_or(Problem::Storage)?;
    if event.ticket != ticket.id || event.version != ticket.version || event.status != ticket.status
    {
        return Err(Problem::Storage);
    }
    Ok(())
}

pub fn create_ticket(repo: &Postgres<'_>, project: Id, change: NewTicket) -> ResultOf<Ticket> {
    atomic(repo, |tx| {
        let insert = Ticket::insert()?
            .set_from(
                Ticket::project()?,
                Project::table()?,
                Project::id()?,
                &project,
            )?
            .set(Ticket::title()?, &change.title)?
            .set(Ticket::priority()?, &change.priority)?;
        let ticket = tx.insert(insert)?.ok_or(Problem::Missing)?;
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
        // Check the transition and the caller's version in the same UPDATE.
        let previous = match change.status.as_bytes() {
            b"open" => "done",
            b"doing" => "open",
            b"done" => "doing",
            _ => return Err(Problem::Conflict),
        };
        let prior = Text::parse(previous.as_bytes(), 5).map_err(|_| Problem::Storage)?;
        let update = Ticket::update(Ticket::id()?, &id)?
            .filter(Ticket::project()?, &project)?
            .filter(Ticket::status()?, &prior)?
            .optimistic_lock(Ticket::version()?, change.version)?
            .set(Ticket::status()?, &change.status)?;
        let Some(ticket) = tx.update(update)? else {
            let existing = tx
                .exists(ticket_by_id(project, id)?)
                .map_err(|_| Problem::Storage)?;
            return Err(if !existing {
                Problem::Missing
            } else {
                Problem::Conflict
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
    let query = page(Activity::select(limit())?, Activity::version()?, after)?;
    let activity = Ticket::activities()?;
    repo.children(&activity, &ticket, query)
        .map_err(|_| Problem::Storage)
}
