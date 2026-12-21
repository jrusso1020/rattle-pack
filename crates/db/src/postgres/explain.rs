//! PostgreSQL 16+ plan inspection for one typed read.
use super::{Error, PgTransaction, Postgres};
use pack_model::{BuildError, Decimal, Dialect, FetchError, FieldCode, Jsonb, SingleQuery};

#[derive(Debug, PartialEq, Eq)]
pub enum ExplainError {
    /// The read could not be rendered as one statement.
    Query(FetchError<Error>),
    Adapter(Error),
    /// The response exceeded the bounded JSON decoder's capacity.
    PlanTooLarge,
    InvalidPlan,
}

impl From<BuildError> for ExplainError {
    fn from(error: BuildError) -> Self {
        Self::Query(FetchError::Build(error))
    }
}

macro_rules! operations {
    ($($kind:ident => $name:literal),+ $(,)?) => {
        /// PostgreSQL plan operations. Unknown names never carry server text.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[non_exhaustive]
        pub enum PlanKind {
            $($kind,)+
            Other,
        }

        impl PlanKind {
            fn parse(name: &str) -> Self {
                match name {
                    $($name => Self::$kind,)+
                    _ => Self::Other,
                }
            }
        }
    }
}

operations! {
    Limit => "Limit", Result => "Result", ProjectSet => "ProjectSet",
    SeqScan => "Seq Scan", IndexScan => "Index Scan", IndexOnlyScan => "Index Only Scan",
    BitmapHeapScan => "Bitmap Heap Scan", BitmapIndexScan => "Bitmap Index Scan",
    BitmapAnd => "BitmapAnd", BitmapOr => "BitmapOr",
    TidScan => "Tid Scan", TidRangeScan => "Tid Range Scan", ForeignScan => "Foreign Scan",
    SubqueryScan => "Subquery Scan", CteScan => "CTE Scan", FunctionScan => "Function Scan",
    ValuesScan => "Values Scan", WorkTableScan => "WorkTable Scan",
    NestedLoop => "Nested Loop", MergeJoin => "Merge Join", HashJoin => "Hash Join",
    Hash => "Hash", Sort => "Sort", IncrementalSort => "Incremental Sort",
    Group => "Group", Aggregate => "Aggregate", WindowAgg => "WindowAgg", Unique => "Unique",
    Materialize => "Materialize", Memoize => "Memoize", Append => "Append",
    MergeAppend => "Merge Append", RecursiveUnion => "Recursive Union", SetOp => "SetOp",
    Gather => "Gather", GatherMerge => "Gather Merge", LockRows => "LockRows",
}

/// A generic plan node. Costs are relative estimates used by the planner.
/// Only catalog names and structured estimates are retained. SQL expressions
/// and all parameter values are omitted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueryPlan {
    pub kind: PlanKind,
    pub relation: Option<String>,
    pub index: Option<String>,
    pub startup_cost: Decimal,
    pub total_cost: Decimal,
    pub rows: u64,
    pub width: u32,
    pub children: Vec<QueryPlan>,
}

impl QueryPlan {
    /// Walk the tree in pre-order, starting with this node.
    pub fn nodes(&self) -> impl Iterator<Item = &Self> {
        let mut pending = vec![self];
        std::iter::from_fn(move || {
            let node = pending.pop()?;
            pending.extend(node.children.iter().rev());
            Some(node)
        })
    }

    fn parse(bytes: &[u8]) -> Result<Self, ExplainError> {
        let document = Jsonb::parse(bytes).map_err(|error| match error {
            FieldCode::TooLong => ExplainError::PlanTooLarge,
            _ => ExplainError::InvalidPlan,
        })?;
        let Some([statement]) = document.as_array() else {
            return Err(ExplainError::InvalidPlan);
        };
        statement
            .get("Plan")
            .and_then(Self::node)
            .ok_or(ExplainError::InvalidPlan)
    }

    fn node(value: &Jsonb) -> Option<Self> {
        let number = |key| value.get(key)?.as_number();
        let cost = |key| {
            number(key)
                .filter(|d| !d.as_str().starts_with('-'))
                .cloned()
        };
        let name = |key| match value.get(key) {
            None => Some(None),
            Some(field) => {
                let text = field.as_str()?;
                if text.is_empty() || text.len() > 63 || text.chars().any(char::is_control) {
                    return None;
                }
                Some(Some(text.to_owned()))
            }
        };
        let mut children = Vec::new();
        if let Some(plans) = value.get("Plans") {
            for plan in plans.as_array()? {
                children.push(Self::node(plan)?);
            }
        }
        Some(Self {
            kind: PlanKind::parse(value.get("Node Type")?.as_str()?),
            relation: name("Relation Name")?,
            index: name("Index Name")?,
            startup_cost: cost("Startup Cost")?,
            total_cost: cost("Total Cost")?,
            rows: number("Plan Rows")?.as_str().parse().ok()?,
            width: number("Plan Width")?.as_str().parse().ok()?,
            children,
        })
    }
}

fn inspect(
    query: impl SingleQuery,
    explain: impl FnOnce(&str) -> Result<Vec<u8>, Error>,
) -> Result<QueryPlan, ExplainError> {
    // Reuse the normal renderer with a capture-only executor. No model rows
    // are requested or decoded and the driver never receives the bindings.
    let mut statement = None;
    query
        .run(Dialect::Postgres, |sql, _, _| {
            if statement.is_some() {
                return Err(Error::InvalidInput);
            }
            statement = Some(sql.to_owned());
            Ok(Vec::new())
        })
        .map_err(ExplainError::Query)?;
    let sql = statement.ok_or(ExplainError::InvalidPlan)?;
    QueryPlan::parse(&explain(&sql).map_err(ExplainError::Adapter)?)
}

impl Postgres<'_> {
    /// Inspect a single typed SELECT in a fresh read-only transaction.
    /// Requires PostgreSQL 16+. The server receives placeholders only.
    ///
    /// A preload may require records from a previous query.
    ///
    /// ```compile_fail,E0277
    /// use pack_db::{associations, model, Id, PageLimit, Postgres};
    /// model! { pub struct Author("authors") { pub id: Id } }
    /// model! { pub struct Book("books") { pub author: Id } }
    /// associations! { pub has_many Author::books(id) => Book::owner(author); }
    /// let page = PageLimit::new(2).unwrap();
    /// let books = Book::select(page).unwrap()
    ///     .preload(Book::owner().unwrap(), Author::select(page).unwrap());
    /// let db = Postgres::new(5432, "pack", "pack_app").unwrap();
    /// let _ = db.explain(books);
    /// ```
    pub fn explain(&self, query: impl SingleQuery) -> Result<QueryPlan, ExplainError> {
        inspect(query, |sql| self.0.explain(sql))
    }
}

impl PgTransaction {
    /// Inspect a generic plan using the current transaction's catalog and settings.
    pub fn explain(&mut self, query: impl SingleQuery) -> Result<QueryPlan, ExplainError> {
        inspect(query, |sql| self.0.explain(sql))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{model, Id, Order, PageLimit, Text};

    model! {
        pub struct Job("jobs") {
            pub id: Id,
            pub label: Text(32) => "job_name",
        }
    }

    #[test]
    fn only_the_statement_shape_reaches_inspection() -> Result<(), ExplainError> {
        let mut jobs = Job::select(PageLimit::new(17).unwrap())?;
        jobs.eq(&Job::label()?, &Text::parse(b"private ' $2;", 32).unwrap())?
            .order_by(&Job::id()?, Order::Asc)?;
        let plan = inspect(jobs.project(Job::id()?)?, |sql| {
            assert_eq!(
                sql,
                r#"SELECT "id" FROM "public"."jobs" WHERE "job_name" = $1 ORDER BY "id" ASC LIMIT $2"#
            );
            Ok(br#"[{"Plan":{
                "Node Type":"Limit","Startup Cost":0.12,"Total Cost":31.45,"Plan Rows":7,"Plan Width":8,
                "Plans":[{"Node Type":"Index Scan","Relation Name":"jobs","Index Name":"jobs_pkey",
                    "Startup Cost":0.12,"Total Cost":123.45,"Plan Rows":50,"Plan Width":8,
                    "Index Cond":"private expression","Filter":"private filter","Alias":"private alias"}]
            }}]"#.to_vec())
        })?;
        assert_eq!(
            plan.nodes().map(|n| n.kind).collect::<Vec<_>>(),
            [PlanKind::Limit, PlanKind::IndexScan]
        );
        assert_eq!(plan.children[0].index.as_deref(), Some("jobs_pkey"));
        assert_eq!(plan.total_cost.as_str(), "31.45");
        assert!(!format!("{plan:?}").contains("private"));
        Ok(())
    }

    #[test]
    fn invalid_nodes_never_produce_partial_plans_or_expose_server_text() {
        for json in [
            "[]",
            "[{},{}]",
            r#"[{"Plan":null}]"#,
            r#"[{"Plan":{"Node Type":"Sort","Startup Cost":0,"Total Cost":2,"Plan Rows":1,"Plan Width":4,"Plans":[{"Filter":"private"}]}}]"#,
            r#"[{"Plan":{"Node Type":"Sort","Startup Cost":0,"Total Cost":2,"Plan Rows":-1,"Plan Width":4}}]"#,
        ] {
            assert_eq!(
                QueryPlan::parse(json.as_bytes()),
                Err(ExplainError::InvalidPlan)
            );
        }
        assert_eq!(
            QueryPlan::parse(&vec![b' '; 8193]),
            Err(ExplainError::PlanTooLarge)
        );
    }
}
