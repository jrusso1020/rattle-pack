//! The application joins typed models to a particular storage adapter.
use crate::input::{Filters, Move, NewTicket};
use pack_db::postgres::{Error, PgTransaction};
use pack_db::{
    associations, db_enum, model, BuildError, ConstraintKind, Database, FieldError, Id,
    LikePattern, Order, PageLimit, PlanError, Postgres, Predicate, Select, Session, Text,
    Timestamp, TransactionError, Uuid, WriteError, WriteSession,
};

model! {
    pub struct Project("projects") {
        #[generated]
        pub id: Id,
        pub name: Text(64),
    }
}

db_enum! {
    pub enum Priority { Normal => "normal", High => "high" }
}

db_enum! {
    pub enum TicketStatus {
        Open => "open",
        InProgress => "doing",
        Done => "done",
    }
}

model! {
    pub struct Ticket("tickets") {
        #[generated]
        pub id: Id,
        #[insert_only]
        pub project: Id => "project_id",
        pub title: Text(128),
        pub priority: Priority,
        pub status: TicketStatus,
        pub version: Id,
        #[generated]
        pub public_id: Uuid,
    }
}

model! {
    pub struct Activity("activity") {
        #[insert_only]
        pub ticket: Id => "ticket_id",
        pub version: Id,
        pub status: TicketStatus,
        #[generated]
        pub occurred_at: Option<Timestamp>,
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
fn write_ticket(
    repo: &Postgres<'_>,
    name: &'static str,
    write: impl FnOnce(&mut PgTransaction) -> ResultOf<Ticket>,
) -> ResultOf<Ticket> {
    repo.plan(name, write)
        .tap("append_activity", record)
        .run()
        .map_err(|failure| match failure {
            TransactionError::Operation(PlanError::Step { name: step, error }) if step == name => {
                error
            }
            _ => Problem::Storage,
        })
}

fn limit() -> PageLimit {
    PageLimit::new(10).unwrap()
}

fn project_page(after: Option<Id>) -> ResultOf<Select<Project>> {
    Ok(Project::select(limit())?.page_by(Project::id()?, Order::Asc, after)?)
}

impl Ticket {
    fn focus() -> ResultOf<Predicate<Self>> {
        let priority = Self::priority()?;
        let status = Self::status()?;
        let active = priority
            .eq(&Priority::High)
            .or(status.eq(&TicketStatus::InProgress))?;
        Ok(active.and(status.eq(&TicketStatus::Done).negate())?)
    }
}

fn ticket_page(filters: Filters) -> ResultOf<Select<Ticket>> {
    let mut query = Ticket::select(limit())?.page_by(Ticket::id()?, Order::Asc, filters.after)?;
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
    repo.transaction(|tx| {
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
    .map_err(|error| match error {
        TransactionError::Operation(problem) => problem,
        _ => Problem::Storage,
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

/// One ticket page of (ticket, project) pairs from one statement.
pub fn inbox(repo: &Postgres<'_>, filters: Filters) -> ResultOf<Vec<Entry>> {
    let query = ticket_page(filters)?.inner_join(Ticket::owner()?)?;
    let rows = repo.all(query).map_err(|_| Problem::Storage)?;
    Ok(rows
        .into_iter()
        .map(|(ticket, project)| Entry { ticket, project })
        .collect())
}

#[derive(Clone, Copy)]
pub enum TicketKey {
    Internal(Id),
    Public(Uuid),
}

fn ticket_lookup(project: Id, key: TicketKey) -> ResultOf<Select<Ticket>> {
    let mut query = Ticket::select(PageLimit::new(1).unwrap())?;
    query.eq(&Ticket::project()?, &project)?;
    match key {
        TicketKey::Internal(id) => query.eq(&Ticket::id()?, &id)?,
        TicketKey::Public(uuid) => query.eq(&Ticket::public_id()?, &uuid)?,
    };
    Ok(query)
}

pub fn find(repo: &Postgres<'_>, project: Id, key: TicketKey) -> ResultOf<Ticket> {
    let query = ticket_lookup(project, key)?;
    let ticket = repo
        .optional(query)
        .map_err(|_| Problem::Storage)?
        .ok_or(Problem::Missing)?;
    let matches = match key {
        TicketKey::Internal(id) => ticket.id == id,
        TicketKey::Public(uuid) => ticket.public_id == uuid,
    };
    if !matches || ticket.project != project {
        return Err(Problem::Storage);
    }
    Ok(ticket)
}

fn record(tx: &mut PgTransaction, ticket: &Ticket) -> ResultOf<()> {
    let insert = Ticket::activities()?
        .insert(ticket)?
        .set(Activity::version()?, &ticket.version)?
        .set(Activity::status()?, &ticket.status)?;
    let event = tx.insert(insert)?.ok_or(Problem::Storage)?;
    if event.occurred_at.is_none()
        || event.ticket != ticket.id
        || event.version != ticket.version
        || event.status != ticket.status
    {
        return Err(Problem::Storage);
    }
    Ok(())
}

pub fn create_ticket(repo: &Postgres<'_>, project: Id, change: NewTicket) -> ResultOf<Ticket> {
    write_ticket(repo, "create_ticket", |tx| {
        let insert = Project::tickets()?
            .insert_by_key(project)?
            .set(Ticket::title()?, &change.title)?
            .set(Ticket::priority()?, &change.priority)?;
        let ticket = tx.insert(insert)?.ok_or(Problem::Missing)?;
        if ticket.project != project
            || ticket.title != change.title
            || ticket.priority != change.priority
            || ticket.status != TicketStatus::Open
            || ticket.version.get() != 1
        {
            return Err(Problem::Storage);
        }
        Ok(ticket)
    })
}

pub fn move_ticket(repo: &Postgres<'_>, project: Id, id: Id, change: Move) -> ResultOf<Ticket> {
    write_ticket(repo, "move_ticket", |tx| {
        // Check the transition and the caller's version in the same UPDATE.
        let prior = match change.status {
            TicketStatus::Open => TicketStatus::Done,
            TicketStatus::InProgress => TicketStatus::Open,
            TicketStatus::Done => TicketStatus::InProgress,
        };
        let update = Project::tickets()?
            .update_by_key(project, Ticket::id()?, &id)?
            .filter(Ticket::status()?, &prior)?
            .optimistic_lock(Ticket::version()?, change.version)?
            .set(Ticket::status()?, &change.status)?;
        let Some(ticket) = tx.update(update)? else {
            let existing = tx
                .exists(ticket_lookup(project, TicketKey::Internal(id))?)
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
        Ok(ticket)
    })
}

pub fn history(
    repo: &Postgres<'_>,
    project: Id,
    id: Id,
    after: Option<Id>,
) -> ResultOf<Vec<Activity>> {
    let (ticket, owner) = repo
        .pluck_one(
            ticket_lookup(project, TicketKey::Internal(id))?,
            (Ticket::id()?, Ticket::project()?),
        )
        .map_err(|_| Problem::Storage)?
        .ok_or(Problem::Missing)?;
    if ticket != id || owner != project {
        return Err(Problem::Storage);
    }
    let query = Activity::select(limit())?.page_by(Activity::version()?, Order::Asc, after)?;
    let activity = Ticket::activities()?;
    repo.children_by_key(&activity, ticket, query)
        .map_err(|_| Problem::Storage)
}
