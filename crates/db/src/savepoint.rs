//! Common scope lifecycle. Driver controls stay private to the database crate.
use super::SavepointError;

pub(crate) trait Control {
    type Error;
    fn begin(&mut self) -> Result<(), Self::Error>;
    fn rewind(&mut self) -> Result<(), Self::Error>;
    fn release(&mut self) -> Result<(), Self::Error>;
    fn require_rollback(&mut self);
}

// Incomplete cleanup and unwinding must never leave a committable transaction.
// Drop is local and infallible. The owner handles full rollback or disconnect.
struct Scope<'a, S: Control> {
    session: &'a mut S,
    released: bool,
}

impl<S: Control> Drop for Scope<'_, S> {
    fn drop(&mut self) {
        if !self.released {
            self.session.require_rollback();
        }
    }
}

pub(crate) fn run<S, T, E>(
    session: &mut S,
    op: impl FnOnce(&mut S) -> Result<T, E>,
) -> Result<T, SavepointError<E, S::Error>>
where
    S: Control,
{
    let mut scope = Scope {
        session,
        released: false,
    };
    scope.session.begin().map_err(SavepointError::Begin)?;
    let result = match op(scope.session) {
        Err(operation) => {
            if let Err(rollback) = scope.session.rewind() {
                return Err(SavepointError::Rollback {
                    operation,
                    rollback: Box::new(rollback),
                });
            }
            Err(operation)
        }
        Ok(value) => Ok(value),
    };
    if let Err(release) = scope.session.release() {
        return Err(SavepointError::Release {
            operation: result.err(),
            release: Box::new(release),
        });
    }
    scope.released = true;
    result.map_err(SavepointError::Operation)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Fake {
        fail: &'static str,
        calls: Vec<&'static str>,
    }

    impl Fake {
        fn step(&mut self, name: &'static str) -> Result<(), &'static str> {
            self.calls.push(name);
            if self.fail == name {
                Err(name)
            } else {
                Ok(())
            }
        }
    }

    impl Control for Fake {
        type Error = &'static str;
        fn begin(&mut self) -> Result<(), Self::Error> {
            self.step("start")
        }
        fn rewind(&mut self) -> Result<(), Self::Error> {
            self.step("rewind")
        }
        fn release(&mut self) -> Result<(), Self::Error> {
            self.step("release")
        }
        fn require_rollback(&mut self) {
            self.calls.push("abort");
        }
    }

    #[test]
    fn recovered_error_and_success_leave_the_outer_scope_usable() {
        let mut tx = Fake::default();
        let result = run(&mut tx, |parent| {
            let nested = run(parent, |_| Err::<(), _>("taken"));
            assert_eq!(nested, Err(SavepointError::Operation("taken")));
            run(parent, |_| Ok::<_, ()>(42))
        });
        assert_eq!(result, Ok(42));
        assert_eq!(
            tx.calls,
            ["start", "start", "rewind", "release", "start", "release", "release"]
        );
    }

    #[test]
    fn failed_controls_preserve_the_error_and_prevent_commit() {
        let attempt = |fail, result: Result<(), &'static str>| {
            let mut tx = Fake {
                fail,
                ..Fake::default()
            };
            let error = run(&mut tx, |session| {
                session.calls.push("op");
                result
            })
            .unwrap_err();
            (error, tx.calls)
        };
        assert_eq!(
            attempt("start", Ok(())),
            (SavepointError::Begin("start"), vec!["start", "abort"])
        );
        assert_eq!(
            attempt("rewind", Err("taken")),
            (
                SavepointError::Rollback {
                    operation: "taken",
                    rollback: Box::new("rewind")
                },
                vec!["start", "op", "rewind", "abort"]
            )
        );
        assert_eq!(
            attempt("release", Err("taken")),
            (
                SavepointError::Release {
                    operation: Some("taken"),
                    release: Box::new("release")
                },
                vec!["start", "op", "rewind", "release", "abort"]
            )
        );
        assert_eq!(
            attempt("release", Ok(())),
            (
                SavepointError::Release {
                    operation: None,
                    release: Box::new("release")
                },
                vec!["start", "op", "release", "abort"]
            )
        );
    }

    // Rattle aborts the process on panic. Exercise the guard on a normal
    // early exit while the transaction is still available for inspection.
    #[cfg(panic = "abort")]
    #[test]
    fn abandoning_an_unreleased_scope_requires_rollback() {
        let mut tx = Fake::default();
        {
            let scope = Scope {
                session: &mut tx,
                released: false,
            };
            scope.session.begin().unwrap();
        }
        assert_eq!(tx.calls, ["start", "abort"]);
    }

    #[cfg(panic = "unwind")]
    #[test]
    fn catching_an_unwind_cannot_commit_a_partial_scope() {
        let mut tx = Fake::default();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = run(&mut tx, |_| -> Result<(), ()> { panic!("cancelled") });
        }));
        assert!(result.is_err());
        assert_eq!(tx.calls, ["start", "abort"]);
    }
}
