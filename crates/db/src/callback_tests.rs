use super::test_session::{Label, Trace};
use super::*;

impl savepoint::Control for Trace {
    type Error = Label;
    fn begin(&mut self) -> Result<(), Label> {
        self.event("mark")
    }
    fn rewind(&mut self) -> Result<(), Label> {
        self.event("rewind")
    }
    fn release(&mut self) -> Result<(), Label> {
        self.event("release")
    }
    fn require_rollback(&mut self) {
        self.event("abort").unwrap();
    }
}

impl SavepointSession for Trace {
    fn savepoint<T, E, F>(&mut self, op: F) -> Result<T, SavepointError<E, Label>>
    where
        F: FnOnce(&mut Self) -> Result<T, E>,
    {
        savepoint::run(self, op)
    }
}

#[test]
fn committed_value_survives_multiple_callback_failures_and_owned_captures() {
    let db = Trace::default();
    let report = db.transaction_with_callbacks_at("snapshot", |tx| {
        let message = String::from("saved");
        let tracker = &db;
        tx.after_commit(move || {
            assert_eq!(message, "saved");
            tracker.event("first")?;
            Err("offline")
        });
        tx.after_rollback(|| db.event("wrong"));
        tx.after_commit(|| Err("busy"));
        tx.after_commit(|| db.event("last"));
        Ok::<_, Label>(42)
    });
    assert_eq!(report.result, Ok(42));
    assert_eq!(
        report.callback_errors,
        [
            CallbackError::AfterCommit("offline"),
            CallbackError::AfterCommit("busy")
        ]
    );
    assert_eq!(db.events(), ["snapshot", "commit", "first", "last"]);
}

#[test]
fn released_callbacks_follow_the_parent_outcome_in_order() {
    for commit in [false, true] {
        let db = Trace::default();
        let report = db.transaction_with_callbacks(|tx| {
            tx.after_commit(|| db.event("parent success"));
            tx.after_rollback(|| db.event("parent failure"));
            tx.savepoint(|child| {
                child.after_commit(|| db.event("child success"));
                child.after_rollback(|| db.event("child failure"));
                Ok::<_, ()>(())
            })
            .unwrap();
            tx.event("after release")?;
            tx.after_commit(|| db.event("tail success"));
            tx.after_rollback(|| db.event("tail failure"));
            if commit {
                Ok(())
            } else {
                Err("cancel")
            }
        });
        assert!(report.callback_errors.is_empty());
        let mut expected = vec!["begin", "mark", "release", "after release"];
        if commit {
            assert_eq!(report.result, Ok(()));
            expected.extend(["commit", "parent success", "child success", "tail success"]);
        } else {
            assert_eq!(report.result, Err(TransactionError::Operation("cancel")));
            expected.extend([
                "rollback",
                "parent failure",
                "child failure",
                "tail failure",
            ]);
        }
        assert_eq!(db.events(), expected);
    }
}

#[test]
fn caught_rollback_runs_only_child_cleanup_and_preserves_its_failure() {
    let db = Trace::default();
    let report = db.transaction_with_callbacks(|tx| {
        tx.after_commit(|| db.event("parent"));
        let failed = tx.savepoint(|child| {
            child.after_commit(|| db.event("wrong"));
            child.after_rollback(|| Err("cleanup"));
            child
                .savepoint(|inner| {
                    inner.after_rollback(|| db.event("grandchild"));
                    inner.after_commit(|| db.event("wrong"));
                    Ok::<_, ()>(())
                })
                .unwrap();
            Err::<(), _>("cancel")
        });
        assert_eq!(failed, Err(SavepointError::Operation("cancel")));
        tx.event("recovered")
    });
    assert_eq!(report.result, Ok(()));
    assert_eq!(
        report.callback_errors,
        [CallbackError::AfterRollback("cleanup")]
    );
    assert_eq!(
        db.events(),
        [
            "begin",
            "mark",
            "mark",
            "release",
            "rewind",
            "release",
            "grandchild",
            "recovered",
            "commit",
            "parent"
        ]
    );
}

#[test]
fn no_callbacks_for_failed_begin_rollback_or_unknown_commit() {
    for fail in ["begin", "rollback", "commit"] {
        let db = Trace {
            fail: Some(fail),
            ..Trace::default()
        };
        let report = db.transaction_with_callbacks(|tx| {
            tx.after_commit(|| db.event("wrong"));
            tx.after_rollback(|| db.event("wrong"));
            if fail == "rollback" {
                Err("cancel")
            } else {
                Ok(())
            }
        });
        assert!(report.callback_errors.is_empty());
        let mut expected = vec!["begin"];
        if fail != "begin" {
            expected.push(fail);
        }
        assert_eq!(db.events(), expected);
        assert_eq!(
            report.result,
            Err(match fail {
                "begin" => TransactionError::Begin("begin"),
                "rollback" => TransactionError::Rollback {
                    operation: "cancel",
                    rollback: "rollback"
                },
                _ => TransactionError::Commit("commit"),
            })
        );
    }
}

#[test]
fn failed_release_defers_cleanup_to_confirmed_outer_rollback() {
    let db = Trace {
        fail: Some("release"),
        ..Trace::default()
    };
    let report = db.transaction_with_callbacks(|tx| {
        tx.savepoint(|child| {
            child.after_commit(|| db.event("wrong"));
            child.after_rollback(|| db.event("cleanup"));
            Ok::<_, ()>(())
        })
    });
    assert!(matches!(
        report.result,
        Err(TransactionError::Operation(SavepointError::Release { .. }))
    ));
    assert_eq!(
        db.events(),
        ["begin", "mark", "release", "abort", "rollback", "cleanup"]
    );
}

#[test]
fn failed_rewind_keeps_original_errors_and_defers_cleanup() {
    let db = Trace {
        fail: Some("rewind"),
        ..Trace::default()
    };
    let report = db.transaction_with_callbacks(|tx| {
        tx.savepoint(|child| {
            child.after_commit(|| db.event("wrong"));
            child.after_rollback(|| db.event("cleanup"));
            Err::<(), _>("cancel")
        })
    });
    assert_eq!(
        report.result,
        Err(TransactionError::Operation(SavepointError::Rollback {
            operation: "cancel",
            rollback: Box::new("rewind")
        }))
    );
    assert_eq!(
        db.events(),
        ["begin", "mark", "rewind", "abort", "rollback", "cleanup"]
    );
}

#[test]
fn postgres_never_classifies_an_uncertain_commit_as_a_rollback() {
    use postgres::{Error, PgTransaction};
    for error in [
        Error::TransactionAborted,
        Error::UnknownOutcome,
        Error::Unavailable,
        Error::Protocol,
    ] {
        assert!(!PgTransaction::commit_rejected(&error));
    }
    for error in [
        Error::SerializationFailure,
        Error::Deadlock,
        Error::Rejected,
        Error::LockNotAvailable,
        Error::QueryCanceled,
    ] {
        assert!(PgTransaction::commit_rejected(&error));
    }
}

#[test]
fn rollback_callback_failure_does_not_replace_the_operation_error() {
    let db = Trace::default();
    let report = db.transaction_with_callbacks(|tx| {
        tx.after_rollback(|| Err("cleanup"));
        tx.after_rollback(|| db.event("last"));
        Err::<(), _>("operation")
    });
    assert_eq!(report.result, Err(TransactionError::Operation("operation")));
    assert_eq!(
        report.callback_errors,
        [CallbackError::AfterRollback("cleanup")]
    );
    assert_eq!(db.events(), ["begin", "rollback", "last"]);
}
