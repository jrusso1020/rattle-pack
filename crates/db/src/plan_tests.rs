use super::test_session::{Label, Trace};
use super::*;

#[test]
fn sandboxed_plan_validates_before_begin_and_returns_only_after_rollback() {
    let db = Trace::default();
    let plan = |name| {
        db.plan("create", |tx| tx.event("create"))
            .then(name, |tx, ()| {
                tx.event("child")?;
                Ok(42)
            })
    };
    assert!(matches!(
        plan("create").sandbox(),
        Err(SandboxError::Operation {
            error: PlanError::DuplicateName { .. },
            rollback: None
        })
    ));
    assert!(db.events().is_empty());
    assert_eq!(plan("child").sandbox(), Ok(42));
    assert_eq!(
        db.events(),
        ["begin", "create", "child", "check", "rollback"]
    );
}

#[test]
fn sandbox_skips_checks_on_failure_and_keeps_both_errors() {
    let db = Trace {
        fail: Some("rollback"),
        ..Trace::default()
    };
    let result = db.plan("create", |_| Err::<(), _>("invalid")).sandbox();
    assert_eq!(
        result,
        Err(SandboxError::Operation {
            error: PlanError::Step {
                name: "create",
                error: "invalid"
            },
            rollback: Some(Box::new("rollback"))
        })
    );
    assert_eq!(db.events(), ["begin", "rollback"]);
    assert_eq!(
        db.sandbox(|_| Ok::<_, ()>(42)),
        Err(SandboxError::Rollback("rollback"))
    );
}

#[test]
fn sandbox_never_runs_a_test_after_failed_begin_or_returns_a_failed_check() {
    let db = Trace {
        fail: Some("begin"),
        ..Trace::default()
    };
    assert_eq!(
        db.sandbox(|_| -> Result<(), ()> { panic!("unexpected callback") }),
        Err(SandboxError::Begin("begin"))
    );
    assert_eq!(db.events(), ["begin"]);
    let db = Trace {
        fail: Some("check"),
        ..Trace::default()
    };
    assert_eq!(
        db.sandbox_at("repeatable", |tx| tx.event("write")),
        Err(SandboxError::Check {
            error: "check",
            rollback: None
        })
    );
    assert_eq!(db.events(), ["repeatable", "write", "check", "rollback"]);
}

#[test]
fn plan_inspects_without_io_and_passes_typed_results_in_order() {
    struct Record(String);
    let db = Trace::default();
    let input = String::from("book");
    let suffix = String::from(" title");
    let plan = db
        .plan("create", |tx| {
            tx.event("create")?;
            Ok::<_, Label>(Record(input))
        })
        .tap("history", |tx, record| {
            assert_eq!(record.0, "book");
            tx.event("history")
        })
        .then("label", |tx, record| {
            tx.event("label")?;
            Ok(record.0 + &suffix)
        });
    assert_eq!(plan.names(), ["create", "history", "label"]);
    assert!(db.events().is_empty());
    assert_eq!(plan.run_at("serializable").unwrap(), "book title");
    assert_eq!(
        db.events(),
        ["serializable", "create", "history", "label", "commit"]
    );
}

#[test]
fn plan_name_errors_precede_begin_and_all_operations() {
    let db = Trace::default();
    let plan = |name| {
        db.plan("create", |tx| tx.event("create"))
            .tap("append", |tx, _| tx.event("append"))
            .then(name, |tx, ()| tx.event("last"))
    };
    assert_eq!(
        plan("create").run(),
        Err(TransactionError::Operation(PlanError::DuplicateName {
            name: "create"
        }))
    );
    for name in ["", "request data", "1start", "a\nb"] {
        assert_eq!(
            plan(name).run_at("repeatable"),
            Err(TransactionError::Operation(PlanError::InvalidName {
                index: 2
            }))
        );
    }
    assert!(db.events().is_empty());
}

#[test]
fn plan_stops_at_the_named_step_and_preserves_its_cause() {
    for (position, name) in ["parent", "history", "response"].into_iter().enumerate() {
        let db = Trace {
            fail: Some(name),
            ..Trace::default()
        };
        let result = db
            .plan("parent", |tx| tx.event("parent"))
            .tap("history", |tx, _| tx.event("history"))
            .then("response", |tx, ()| tx.event("response"))
            .run();
        assert_eq!(
            result,
            Err(TransactionError::Operation(PlanError::Step {
                name,
                error: name
            }))
        );
        let mut expected = ["begin", "parent", "history", "response"][..position + 2].to_vec();
        expected.push("rollback");
        assert_eq!(db.events(), expected);
    }
}

#[test]
fn plan_keeps_lifecycle_failures_separate_and_never_retries() {
    for failure in ["begin", "rollback", "commit"] {
        let db = Trace {
            fail: Some(failure),
            ..Trace::default()
        };
        let result = db
            .plan("save", |tx| tx.event("write"))
            .then("audit", |tx, ()| {
                tx.event("record")?;
                if failure == "rollback" {
                    Err("rejected")
                } else {
                    Ok(42)
                }
            })
            .run();
        match failure {
            "begin" => {
                assert_eq!(result, Err(TransactionError::Begin("begin")));
                assert_eq!(db.events(), ["begin"]);
            }
            "rollback" => {
                assert_eq!(
                    result,
                    Err(TransactionError::Rollback {
                        operation: PlanError::Step {
                            name: "audit",
                            error: "rejected"
                        },
                        rollback: "rollback",
                    })
                );
                assert_eq!(db.events(), ["begin", "write", "record", "rollback"]);
            }
            _ => {
                assert_eq!(result, Err(TransactionError::Commit("commit")));
                assert_eq!(db.events(), ["begin", "write", "record", "commit"]);
            }
        }
    }
}

#[test]
fn single_step_validates_the_name_boundary_before_execution() {
    let db = Trace::default();
    let plan = db.plan(
        "abcdefghijklmnopqrstuvwxyz_abcdefghijklmnopqrstuvwxyz_123456789",
        |tx| tx.event("write"),
    );
    assert_eq!(plan.names()[0].len(), 63);
    assert_eq!(plan.validate(), Ok(()));
    assert!(db.events().is_empty());
    assert_eq!(plan.run(), Ok(()));
    assert_eq!(db.events(), ["begin", "write", "commit"]);

    let invalid = db.plan(
        "abcdefghijklmnopqrstuvwxyz_abcdefghijklmnopqrstuvwxyz_1234567890",
        |_| Ok::<_, Label>(()),
    );
    assert_eq!(invalid.validate(), Err(PlanError::InvalidName { index: 0 }));
    assert_eq!(db.events(), ["begin", "write", "commit"]);
}

#[test]
fn callers_can_extend_a_returned_plan_and_inspect_its_full_scope() {
    fn create<D: Database>(
        db: &D,
    ) -> TransactionPlan<'_, D, impl PlanSteps<D::Tx, Output = String, Error = Label>> {
        db.plan("insert", |_| Ok(String::from("draft")))
            .tap("record", |_, _| Ok(()))
    }
    let db = Trace::default();
    let plan = create(&db).then("length", |_, text| Ok(text.len()));
    assert_eq!(plan.names(), ["insert", "record", "length"]);
    assert_eq!(plan.run(), Ok(5));
    assert_eq!(
        create(&db).tap("insert", |_, _| Ok(())).validate(),
        Err(PlanError::DuplicateName { name: "insert" })
    );
    assert_eq!(db.events(), ["begin", "commit"]);
}
