//! Run scripts/showcase isolation against a fresh local PostgreSQL fixture.
use pack_db::postgres::{Error, PgTransaction};
use pack_db::schema::{Change, Kind, Table};
use pack_db::{
    model, Database, Id, Isolation, Migration, PageLimit, Postgres, PostgresSchema, Session,
    TransactionError, TransactionIsolation, Update, WriteError, WriteSession,
};

model! {
    pub struct Responder("responders") {
        pub id: Id,
        pub on_call: bool,
    }
}

fn install(db: &Postgres<'_>) {
    let roster = Table::new("responders")
        .add("id", Kind::Identity)
        .add("on_call", Kind::Boolean(None));
    let migration =
        Migration::schema(1, "roster", PostgresSchema, &[Change::CreateTable(roster)]).unwrap();
    db.migrate(&[migration]).unwrap();
    for _ in 0..2 {
        let row = Responder::insert()
            .unwrap()
            .set(Responder::on_call().unwrap(), &true)
            .unwrap();
        db.insert(row).unwrap().unwrap();
    }
}

fn available(tx: &mut PgTransaction) -> u64 {
    let mut query = Responder::select(PageLimit::new(2).unwrap()).unwrap();
    query.eq(&Responder::on_call().unwrap(), &true).unwrap();
    tx.count_all(query).unwrap()
}

fn duty(id: i64, value: bool) -> Update<Responder> {
    Responder::update(Responder::id().unwrap(), &Id::new(id).unwrap())
        .unwrap()
        .set(Responder::on_call().unwrap(), &value)
        .unwrap()
}

fn check_level(tx: &mut PgTransaction, expected: &[u8]) {
    let actual = tx
        .query("SELECT current_setting('transaction_isolation')", &[], 1)
        .unwrap();
    assert_eq!(actual, [vec![Some(expected.to_vec())]]);
}

fn snapshots(db: &Postgres<'_>) {
    db.transaction_at(Isolation::ReadCommitted, |tx| {
        check_level(tx, b"read committed");
        assert_eq!(available(tx), 2);
        db.update(duty(1, false)).unwrap().unwrap();
        assert_eq!(available(tx), 1);
        Ok::<_, Error>(())
    })
    .unwrap();
    db.update(duty(1, true)).unwrap().unwrap();
    println!("Read Committed saw the second connection take responder 1 off call.");

    let result = db.transaction_at(Isolation::RepeatableRead, |tx| {
        check_level(tx, b"repeatable read");
        assert_eq!(available(tx), 2);
        db.update(duty(1, false)).unwrap().unwrap();
        assert_eq!(available(tx), 2);
        tx.update(duty(1, true))
    });
    assert!(matches!(
        result,
        Err(TransactionError::Operation(WriteError::Adapter(
            Error::SerializationFailure
        )))
    ));
    db.update(duty(1, true)).unwrap().unwrap();
    println!("Repeatable Read kept the original count and rejected a stale update.");
}

// Both responders see a colleague available. Their changes touch different rows.
// If both transactions committed, the team would have nobody on call.
fn handoff(db: &Postgres<'_>) {
    let rolled_back = std::cell::Cell::new(false);
    let report = db.transaction_with_callbacks_at(Isolation::Serializable, |first| {
        first.after_commit(|| panic!("conflicting handoff committed"));
        first.after_rollback(|| {
            rolled_back.set(true);
            Ok::<_, ()>(())
        });
        let mut second = db.begin_at(Isolation::Serializable).unwrap();
        check_level(first, b"serializable");
        check_level(&mut second, b"serializable");
        assert_eq!(available(first), 2);
        assert_eq!(available(&mut second), 2);
        first.update(duty(1, false))?.unwrap();
        second.update(duty(2, false))?.unwrap();
        second.commit().unwrap();
        Ok::<_, WriteError<Error>>(())
    });
    assert_eq!(
        report.result,
        Err(TransactionError::Commit(Error::SerializationFailure))
    );
    assert!(rolled_back.get() && report.callback_errors.is_empty());
    println!("Serializable rejected the second commit and kept responder 1 on call.");
}

fn main() {
    let db = Postgres::new(5432, "pack", "postgres").unwrap();
    install(&db);
    snapshots(&db);
    handoff(&db);
}
