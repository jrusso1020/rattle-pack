use super::adapter::Sqlite;
use crate::pack_db::{Database, SavepointError, SavepointSession, Session};

fn empty(db: &Sqlite, table: &str) -> Option<bool> {
    Some(
        db.select(&format!("SELECT id FROM public.{table}"), &[], 10)
            .ok()?
            .is_empty(),
    )
}

pub fn run() -> Option<()> {
    let file = std::env::args().nth(1)?;
    let db = Sqlite::open(file.clone()).ok()?;
    db.transaction(|tx| {
        tx.query(
            "CREATE TABLE public.lifecycle(id INTEGER PRIMARY KEY)",
            &[],
            0,
        )
    })
    .ok()?;
    db.transaction(|tx| tx.query("INSERT INTO public.lifecycle VALUES(1)", &[], 0))
        .ok()?;
    let mut tx = db.begin().ok()?;
    if tx
        .query("INSERT OR ROLLBACK INTO public.lifecycle VALUES(1)", &[], 0)
        .is_ok()
    {
        return None;
    }
    if tx
        .query("INSERT INTO public.lifecycle VALUES(2)", &[], 0)
        .is_ok()
        || tx.commit().is_ok()
    {
        return None;
    }
    if db.select("SELECT id FROM public.lifecycle", &[], 10).ok()?
        != vec![vec![Some(b"1".to_vec())]]
    {
        return None;
    }
    db.transaction(|tx| tx.query("DELETE FROM public.lifecycle", &[], 0))
        .ok()?;

    let mut tx = db.begin().ok()?;
    tx.query("INSERT INTO public.lifecycle VALUES(1)", &[], 0)
        .ok()?;
    if tx.query("/* scope escape */ COMMIT", &[], 0).is_ok() {
        return None;
    }
    tx.rollback().ok()?;
    if !empty(&db, "lifecycle")? {
        return None;
    }

    // The pinned native runtime traps panics rather than unwinding. Keep the
    // explicit probe isolated so it cannot masquerade as a passing regression.
    if std::env::args().nth(2).as_deref() == Some("--panic-probe") {
    let mut tx = db.begin().ok()?;
    tx.query("INSERT INTO public.lifecycle VALUES(1)", &[], 0)
        .ok()?;
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _: Result<(), SavepointError<(), String>> = tx.savepoint(|inner| {
            inner
                .query("INSERT INTO public.lifecycle VALUES(2)", &[], 0)
                .unwrap();
            panic!("synthetic native callback panic");
        });
    }));
    if caught.is_ok()
        || tx
            .query("INSERT INTO public.lifecycle VALUES(3)", &[], 0)
            .is_ok()
        || tx.commit().is_ok()
    {
        return None;
    }
    if !empty(&db, "lifecycle")? {
        return None;
    }

    }

    // Script execution must observe implicit rollback before another write.
    let mut tx = db.begin().ok()?;
    let migration = crate::pack_db::Migration::new(2, "implicit rollback", "INSERT INTO public.lifecycle VALUES(1); INSERT OR ROLLBACK INTO public.lifecycle VALUES(1)");
    if crate::pack_model::migration::MigrationSession::install(&mut tx, &migration).is_ok()
        || tx.query("INSERT INTO public.lifecycle VALUES(7)", &[], 0).is_ok()
        || tx.commit().is_ok() { return None; }
    if !empty(&db, "lifecycle")? { return None; }

    let other = Sqlite::open(format!("{file}.replacement")).ok()?;
    let mut tx = db.begin().ok()?;
    let mut replacement = other.begin().ok()?;
    let result = tx.savepoint(|inner| {
        inner
            .query("INSERT INTO public.lifecycle VALUES(1)", &[], 0)
            .unwrap();
        std::mem::swap(inner, &mut replacement);
        if replacement.commit().is_ok() {
            return Err(());
        }
        Ok(())
    });
    if !matches!(result, Err(SavepointError::Release { .. })) || tx.commit().is_ok() {
        return None;
    }
    if !empty(&db, "lifecycle")? {
        return None;
    }

    db.transaction(|tx| tx.query("CREATE TABLE public.cap(id INTEGER, body TEXT)", &[], 0))
        .ok()?;
    db.transaction(|tx| {
        tx.query(
            "INSERT INTO public.cap VALUES(1,'original'),(1,'original')",
            &[],
            0,
        )
    })
    .ok()?;
    let mut tx = db.begin().ok()?;
    if tx
        .query("UPDATE public.cap SET body='changed' RETURNING id", &[], 1)
        .is_ok()
        || tx
            .query("INSERT INTO public.lifecycle VALUES(9)", &[], 0)
            .is_ok()
        || tx.commit().is_ok()
    {
        return None;
    }
    if db.select("SELECT body FROM public.cap", &[], 2).ok()?
        != vec![
            vec![Some(b"original".to_vec())],
            vec![Some(b"original".to_vec())],
        ]
    {
        return None;
    }
    let mut tx = db.begin().ok()?;
    if tx
        .query(
            "UPDATE public.cap SET body=hex(zeroblob(600000)) RETURNING body",
            &[],
            2,
        )
        .is_ok()
        || tx.commit().is_ok()
    {
        return None;
    }
    if db.select("SELECT body FROM public.cap", &[], 2).ok()?
        != vec![
            vec![Some(b"original".to_vec())],
            vec![Some(b"original".to_vec())],
        ]
    {
        return None;
    }
    db.transaction(|tx| tx.query("INSERT INTO public.lifecycle VALUES(9)", &[], 0))
        .ok()?;
    Some(())
}
