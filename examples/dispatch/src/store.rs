//! The application joins typed models to a particular storage adapter.
use crate::input::{Filters, Move, NewTicket, TicketFilter};
use pack_db::postgres::{Error, PgTransaction};
use pack_db::{
    associations, db_enum, model, BuildError, ConstraintKind, Database, FieldError, Id, Inner,
    Join, JoinPath, LikePattern, Order, PageLimit, PlanError, Postgres, Predicate, Select, Text,
    Timestamp, TransactionError, Uuid, WithChildren, WriteError, WriteOutcome, WriteSession,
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
        #[lock_version]
        pub version: Id,
        #[generated]
        pub public_id: Uuid,
    }
    keys {
        pub on_board(project, id);
        pub public_key(project, public_id: Uuid);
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
    keys { pub identity(ticket, version); }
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
pub struct WriteReport {
    pub operation: &'static str,
    pub outcome: &'static str,
    pub step: &'static str,
    pub duration_us: u64,
}

fn write_ticket(
    report: &mut Option<WriteReport>,
    repo: &Postgres<'_>,
    name: &'static str,
    write: impl FnOnce(&mut PgTransaction) -> ResultOf<Ticket>,
) -> ResultOf<Ticket> {
    let start = std::time::Instant::now();
    let result = repo.plan(name, write).tap("append_activity", record).run();
    // Only a failed step followed by successful rollback is a rollback.
    // Plan validation can fail before the driver even opens a connection.
    let (outcome, step) = match &result {
        Ok(_) => ("committed", "commit"),
        Err(TransactionError::Operation(PlanError::Step { name, .. })) => ("rolled_back", *name),
        Err(TransactionError::Operation(_)) => ("invalid_plan", "validate"),
        Err(TransactionError::Begin(_)) => ("begin_failed", "begin"),
        Err(TransactionError::Rollback { .. }) => ("rollback_failed", "rollback"),
        Err(TransactionError::Commit(_)) => ("commit_error", "commit"),
    };
    *report = Some(WriteReport {
        operation: name,
        outcome,
        step,
        duration_us: start.elapsed().as_micros() as u64,
    });
    result.map_err(|failure| match failure {
        TransactionError::Operation(PlanError::Step { name: step, error }) if step == name => error,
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

pub fn previews(
    repo: &Postgres<'_>,
    after: Option<Id>,
    resume: Option<(Id, Id)>,
) -> ResultOf<Vec<WithChildren<Id, Id>>> {
    let mut focus = Ticket::select(PageLimit::new(2).unwrap())?;
    focus.filter(Ticket::focus()?)?;
    let mut page = project_page(after)?.join_per_parent(
        Project::tickets()?,
        focus,
        Ticket::id()?,
        Order::Asc,
    )?;
    if let Some((project, ticket)) = resume {
        page.after(project, ticket)?;
    }
    repo.all(page.select(Project::id()?, Ticket::id()?)?)
        .map_err(|_| Problem::Storage)
}

pub struct Workload {
    pub project: Project,
    pub focus_count: u64,
    pub first_ticket_id: Option<Id>,
}

pub fn workload(repo: &Postgres<'_>, after: Option<Id>) -> ResultOf<Vec<Workload>> {
    let mut join = project_page(after)?.left_join(Project::tickets()?)?;
    // Keep every project, even when none of its tickets needs attention.
    join.on(Ticket::focus()?)?;
    let groups = join.group_by((Project::id()?, Project::name()?))?;
    let rows = repo
        .grouped(groups, (Ticket::id()?.count(), Ticket::id()?.min()))
        .map_err(|_| Problem::Storage)?;
    let mut result = Vec::new();
    for ((id, name), (focus_count, first_ticket_id)) in rows {
        result.push(Workload {
            project: Project { id, name },
            focus_count,
            first_ticket_id,
        });
    }
    Ok(result)
}

pub fn projects(
    repo: &Postgres<'_>,
    after: Option<Id>,
    filter: Option<TicketFilter>,
) -> ResultOf<Vec<Project>> {
    let mut query = project_page(after)?;
    if let Some(filter) = filter {
        let tickets = Project::tickets()?;
        query.filter(match filter {
            TicketFilter::Any => tickets.exists()?,
            TicketFilter::None => tickets.missing()?,
            TicketFilter::Focus => tickets.exists_where(Ticket::focus()?)?,
            TicketFilter::EverDone => tickets.exists_where(
                Ticket::activities()?.exists_where(Activity::status()?.eq(&TicketStatus::Done))?,
            )?,
        })?;
    }
    repo.all(query).map_err(|_| Problem::Storage)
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
    Ok(match key {
        TicketKey::Internal(id) => Ticket::on_board()?.select((project, id))?,
        TicketKey::Public(uuid) => Ticket::public_key()?.select((project, uuid))?,
    })
}

pub fn find(repo: &Postgres<'_>, project: Id, key: TicketKey) -> ResultOf<Ticket> {
    let query = ticket_lookup(project, key)?;
    let ticket = repo
        .optional(query)
        .map_err(|_| Problem::Storage)?
        .ok_or(Problem::Missing)?;
    let matches = match key {
        TicketKey::Internal(id) => Ticket::on_board()?.value(&ticket)? == (project, id),
        TicketKey::Public(uuid) => Ticket::public_key()?.value(&ticket)? == (project, uuid),
    };
    if !matches {
        return Err(Problem::Storage);
    }
    Ok(ticket)
}

fn record(tx: &mut PgTransaction, ticket: &Ticket) -> ResultOf<()> {
    let identity = Activity::identity()?;
    let insert = Ticket::activities()?
        .insert_with_key(ticket, &identity, ticket.version)?
        .set(Activity::status()?, &ticket.status)?;
    let event = tx.insert(insert)?.ok_or(Problem::Storage)?;
    if event.occurred_at.is_none()
        || identity.value(&event)? != (ticket.id, ticket.version)
        || event.status != ticket.status
    {
        return Err(Problem::Storage);
    }
    Ok(())
}

pub fn create_ticket(
    report: &mut Option<WriteReport>,
    repo: &Postgres<'_>,
    project: Id,
    change: NewTicket,
) -> ResultOf<Ticket> {
    write_ticket(report, repo, "create_ticket", |tx| {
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

pub fn move_ticket(
    report: &mut Option<WriteReport>,
    repo: &Postgres<'_>,
    project: Id,
    id: Id,
    change: Move,
) -> ResultOf<Ticket> {
    write_ticket(report, repo, "move_ticket", |tx| {
        // Check the transition and the caller's version in the same UPDATE.
        let prior = match change.status {
            TicketStatus::Open => TicketStatus::Done,
            TicketStatus::InProgress => TicketStatus::Open,
            TicketStatus::Done => TicketStatus::InProgress,
        };
        let update = Ticket::on_board()?
            .update((project, id))?
            .guard(Ticket::status()?, &prior)?
            .expect_version(change.version)?
            .set(Ticket::status()?, &change.status)?;
        let ticket = match tx.update_checked(update)? {
            WriteOutcome::Applied(row) => row,
            WriteOutcome::Missing => return Err(Problem::Missing),
            WriteOutcome::Conflict => return Err(Problem::Conflict),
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

pub struct EventDetails {
    pub event: Activity,
    pub ticket: Ticket,
    pub project: Project,
}

type EventQuery = JoinPath<Join<Activity, Ticket, Inner>, Project, Inner>;

fn event_query(project: Id, id: Id, version: Id) -> ResultOf<EventQuery> {
    let events = Activity::identity()?.select((id, version))?;
    let mut tickets = events.inner_join(Activity::parent()?)?;
    tickets.on(Ticket::project()?.eq(&project))?;
    let query = tickets.inner_join(Ticket::owner()?)?;
    Ok(query)
}

fn event_row(
    repo: &Postgres<'_>,
    project: Id,
    id: Id,
    version: Id,
) -> ResultOf<((Activity, Ticket), Project)> {
    let query = event_query(project, id, version)?;
    repo.optional(query)
        .map_err(|_| Problem::Storage)?
        .ok_or(Problem::Missing)
}

fn checked_event(
    row: ((Activity, Ticket), Project),
    project: Id,
    id: Id,
    version: Id,
) -> ResultOf<EventDetails> {
    let ((event, ticket), owner) = row;
    if owner.id != project || ticket.id != id || event.version != version {
        return Err(Problem::Storage);
    }
    Ok(EventDetails {
        event,
        ticket,
        project: owner,
    })
}

/// Read the historical transition and current board context in one snapshot.
pub fn event(repo: &Postgres<'_>, project: Id, id: Id, version: Id) -> ResultOf<EventDetails> {
    checked_event(event_row(repo, project, id, version)?, project, id, version)
}

pub fn history(
    repo: &Postgres<'_>,
    project: Id,
    id: Id,
    after: Option<Id>,
) -> ResultOf<Vec<Activity>> {
    let mut ticket = ticket_lookup(project, TicketKey::Internal(id))?;
    ticket.with_limit(limit());
    let mut query = ticket.left_join(Ticket::activities()?)?;
    // Keep the ticket visible when the cursor is past the last event.
    if let Some(version) = after {
        query.on(Activity::version()?.gt(&version))?;
    }
    query.order_by(&Activity::version()?, Order::Asc)?;
    let fields = query.select(
        (Ticket::id()?, Ticket::project()?),
        (
            Activity::version()?,
            Activity::status()?,
            Activity::occurred_at()?.optional(),
        ),
    )?;
    let rows = repo.all(fields).map_err(|_| Problem::Storage)?;
    if rows.is_empty() {
        return Err(Problem::Missing);
    }
    let mut events = Vec::new();
    for ((ticket, owner), event) in rows {
        if ticket != id || owner != project {
            return Err(Problem::Storage);
        }
        if let Some((version, status, occurred_at)) = event {
            events.push(Activity {
                ticket,
                version,
                status,
                occurred_at,
            });
        }
    }
    Ok(events)
}
