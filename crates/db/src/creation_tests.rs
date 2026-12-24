use super::*;
use std::collections::VecDeque;

model! {
    #[derive(Debug, PartialEq, Eq)]
    struct Item("items") {
        id: Id,
        owner: Id => "owner_id",
        name: Text(32),
        retired: Option<Id>,
    }
}

model! { struct Owner("owners") { id: Id } }
associations! { has_many Owner::items(id) => Item::parent(owner); }

fn candidate() -> Insert<Item> {
    Item::insert()
        .unwrap()
        .set(
            Item::name().unwrap(),
            &Text::parse(b"Ada's $1", 32).unwrap(),
        )
        .unwrap()
        .set(Item::owner().unwrap(), &Id::new(2).unwrap())
        .unwrap()
        .set_null(Item::retired().unwrap())
        .unwrap()
}

fn key() -> Conflict<Item> {
    Conflict::on(Item::owner().unwrap())
        .and(Item::name().unwrap())
        .unwrap()
        .where_null(Item::retired().unwrap())
        .unwrap()
}

fn found() -> RawRows {
    vec![vec![
        Some(b"5".to_vec()),
        Some(b"2".to_vec()),
        Some(b"Ada's $1".to_vec()),
        None,
    ]]
}

struct Script(VecDeque<(&'static str, RawRows)>);

impl Session for Script {
    type Error = &'static str;
    fn dialect(&self) -> Dialect {
        Dialect::Postgres
    }
    fn query(&mut self, _: &'static str, _: &[&[u8]], _: usize) -> Result<RawRows, Self::Error> {
        panic!("unexpected static SQL")
    }
    fn select(&mut self, sql: &str, params: &[&[u8]], cap: usize) -> Result<RawRows, Self::Error> {
        let (expected, rows) = self.0.pop_front().unwrap();
        if expected == "exists" {
            assert_eq!(
                sql,
                r#"SELECT EXISTS (SELECT 1 FROM "public"."items" WHERE "id" = $1 AND "owner_id" = $2)"#
            );
            assert_eq!(params, [b"5", b"2"]);
            assert_eq!(cap, 1);
            return Ok(rows);
        }
        assert_eq!(expected, "read");
        assert_eq!(
            sql,
            r#"SELECT "id", "owner_id", "name", "retired" FROM "public"."items" WHERE "owner_id" = $1 AND "name" = $2 AND "retired" IS NULL LIMIT $3"#
        );
        assert_eq!(params, [b"2".as_slice(), b"Ada's $1", b"2"]);
        assert_eq!(cap, 2);
        Ok(rows)
    }
    fn commit(self) -> Result<(), Self::Error> {
        assert!(self.0.is_empty());
        Ok(())
    }
    fn rollback(self) -> Result<(), Self::Error> {
        assert!(self.0.is_empty());
        Ok(())
    }
}

impl WriteSession for Script {
    fn execute_write(&mut self, statement: &WriteStatement) -> Result<RawRows, Self::Error> {
        let (expected, rows) = self.0.pop_front().unwrap();
        if expected == "delete" {
            assert_eq!(
                statement.sql(),
                r#"DELETE FROM "public"."items" WHERE "id" = $1 AND "owner_id" = $2 AND "retired" = $3 RETURNING "id", "owner_id", "name", "retired""#
            );
            assert_eq!(
                statement.bindings(),
                [
                    Some(b"5".to_vec()),
                    Some(b"2".to_vec()),
                    Some(b"7".to_vec())
                ]
            );
            return Ok(rows);
        }
        if expected == "update" {
            assert_eq!(
                statement.sql(),
                r#"UPDATE "public"."items" SET "name" = $1 WHERE "id" = $2 AND "retired" = $3 AND "owner_id" = $4 RETURNING "id", "owner_id", "name", "retired""#
            );
            assert_eq!(
                statement.bindings()[1..],
                [
                    Some(b"5".to_vec()),
                    Some(b"7".to_vec()),
                    Some(b"2".to_vec())
                ]
            );
            return Ok(rows);
        }
        assert_eq!(expected, "insert");
        assert!(statement.sql().ends_with(r#"ON CONFLICT ("owner_id", "name") WHERE "retired" IS NULL DO NOTHING RETURNING "id", "owner_id", "name", "retired""#));
        assert_eq!(
            statement.bindings(),
            [Some(b"Ada's $1".to_vec()), Some(b"2".to_vec()), None]
        );
        Ok(rows)
    }
}

#[test]
fn lookup_order_and_skip_reread_use_the_same_scope() {
    for (steps, lookup_first, created) in [
        (vec![("read", found())], true, false),
        (vec![("read", vec![]), ("insert", found())], true, true),
        (
            vec![("read", vec![]), ("insert", vec![]), ("read", found())],
            true,
            false,
        ),
        (vec![("insert", found())], false, true),
        (vec![("insert", vec![]), ("read", found())], false, false),
    ] {
        let mut tx = Script(steps.into());
        let outcome = if lookup_first {
            tx.find_or_create(candidate(), key())
        } else {
            tx.create_or_find(candidate(), key())
        }
        .unwrap();
        assert_eq!(matches!(outcome, Creation::Created(_)), created);
        assert_eq!(outcome.into_record().id.get(), 5);
        tx.commit().unwrap();
    }
}

#[test]
fn missing_ambiguous_or_invalid_winners_are_never_reported_as_created() {
    let after_skip = |rows| {
        let mut tx = Script([("insert", vec![]), ("read", rows)].into());
        let result = tx.create_or_find(candidate(), key());
        tx.rollback().unwrap();
        result
    };
    assert_eq!(after_skip(vec![]), Err(WriteError::ConflictNotFound));
    assert!(matches!(
        after_skip(vec![vec![None]]),
        Err(WriteError::Lookup(FetchError::Decode { .. }))
    ));
    assert!(matches!(
        after_skip([found(), found()].concat()),
        Err(WriteError::TooManyRows)
    ));
}

struct Offline;
impl Database for Offline {
    type Error = &'static str;
    type Tx = Script;
    fn dialect(&self) -> Dialect {
        Dialect::Postgres
    }
    fn select(&self, _: &str, _: &[&[u8]], _: usize) -> Result<RawRows, Self::Error> {
        panic!("must not read outside a transaction")
    }
    fn begin(&self) -> Result<Script, Self::Error> {
        panic!("invalid input must not open a connection")
    }
}

#[test]
fn incomplete_and_ambiguous_keys_fail_before_begin() -> Result<(), BuildError> {
    let rejected = |row, key, error| {
        assert_eq!(
            Offline.find_or_create(row, key),
            Err(TransactionError::Operation(WriteError::Build(error)))
        )
    };
    rejected(
        candidate(),
        Conflict::on(Item::id()?),
        BuildError::MissingAssignment { column: "id" },
    );
    rejected(
        candidate(),
        Conflict::on(Item::retired()?),
        BuildError::NullKey,
    );
    rejected(
        candidate(),
        key().replace(Item::id()?)?,
        BuildError::LookupReplacement,
    );
    rejected(
        candidate(),
        key().if_newer(Item::id()?)?,
        BuildError::LookupReplacement,
    );
    rejected(
        candidate(),
        Conflict::on(Item::owner()?).where_not_null(Item::retired()?)?,
        BuildError::OutsidePredicate { column: "retired" },
    );
    rejected(
        candidate().on_conflict(key())?,
        key(),
        BuildError::DuplicateColumn,
    );
    let incomplete = Item::insert()?.set(Item::owner()?, &Id::new(2).unwrap())?;
    rejected(
        incomplete,
        Conflict::on(Item::owner()?).where_null(Item::retired()?)?,
        BuildError::MissingAssignment { column: "retired" },
    );
    let from = Item::insert()?.set_from(
        Item::owner()?,
        Item::table()?,
        Item::id()?,
        &Id::new(2).unwrap(),
    )?;
    rejected(from, Conflict::on(Item::owner()?), BuildError::LookupSource);
    Ok(())
}

#[test]
fn association_lookup_requires_the_owner_before_opening_a_connection() -> Result<(), BuildError> {
    let owner = Owner {
        id: Id::new(2).unwrap(),
    };
    let name = Text::parse(b"Ada's $1", 32).unwrap();
    let proposal = || Owner::items()?.insert(&owner)?.set(Item::name()?, &name);
    let error = Err(TransactionError::Operation(WriteError::Build(
        BuildError::ProtectedColumn,
    )));
    assert_eq!(
        Offline.find_or_create(proposal()?, Conflict::on(Item::name()?)),
        error
    );
    assert_eq!(
        Offline.create_or_find(proposal()?, Conflict::on(Item::name()?)),
        error
    );

    let mut tx = Script(VecDeque::from([("read", found())]));
    let item = tx
        .find_or_create(proposal()?.set_null(Item::retired()?)?, key())
        .unwrap();
    assert!(matches!(item, Creation::Found(row) if row.owner == owner.id));
    tx.commit().unwrap();
    Ok(())
}

#[test]
fn oversized_values_fail_before_lookup_or_write() -> Result<(), BuildError> {
    model! {
        #[derive(Debug, PartialEq, Eq)]
        struct Article("articles") {
            id: Id,
            body: Text(9000),
        }
    }
    let id = Id::new(1).unwrap();
    let oversized = Text::parse(&[b'x'; 8193], 9000).unwrap();
    let proposal = || {
        Article::insert()?
            .set(Article::id()?, &id)?
            .set(Article::body()?, &oversized)
    };
    let error = Err(TransactionError::Operation(WriteError::Build(
        BuildError::InvalidBinding,
    )));
    assert_eq!(
        Offline.find_or_create(proposal()?, Conflict::on(Article::id()?)),
        error
    );
    assert_eq!(
        Offline.create_or_find(proposal()?, Conflict::on(Article::id()?)),
        error
    );

    let valid = Text::parse(&[b'x'; 8192], 9000).unwrap();
    assert!(Article::insert()?
        .set(Article::body()?, &valid)?
        .statement()
        .is_ok());
    let edit = Article::update(Article::id()?, &id)?.set(Article::body()?, &oversized)?;
    assert_eq!(edit.statement().err(), Some(BuildError::InvalidBinding));
    let delete = Delete::new(Article::table()?, Article::body()?, &oversized)?;
    assert_eq!(delete.statement().err(), Some(BuildError::InvalidBinding));
    Ok(())
}

model! { struct Topic("topics") { id: Id } }
model! { struct Subscription("subscriptions") { owner: Id, topic: Id } }
associations! {
    has_many Owner::subscriptions(id) => Subscription::subscriber(owner);
    has_many Topic::subscriptions(id) => Subscription::channel(topic);
}

#[test]
fn through_lookup_needs_both_endpoints_before_connecting() -> Result<(), BuildError> {
    let subs = Owner::subscriptions()?.through(Subscription::channel()?);
    let new = || subs.attach_by_keys(Id::new(1).unwrap(), Id::new(2).unwrap());
    let expected = Some(TransactionError::Operation(WriteError::Build(
        BuildError::ProtectedColumn,
    )));
    assert_eq!(
        Offline
            .find_or_create(new()?, Conflict::on(Subscription::owner()?))
            .err(),
        expected
    );
    assert_eq!(
        Offline
            .create_or_find(new()?, Conflict::on(Subscription::topic()?))
            .err(),
        expected
    );
    Ok(())
}

#[test]
fn checked_update_retains_filters_after_a_state_guard_and_never_retries() {
    let change = || -> Result<Update<Item>, BuildError> {
        Item::update(Item::id()?, &Id::new(5).unwrap())?
            .guard(Item::retired()?, &Id::new(7).unwrap())?
            .filter(Item::owner()?, &Id::new(2).unwrap())?
            .set(Item::name()?, &Text::parse(b"Ada's $1", 32).unwrap())
    };
    let mut success = Script([("update", found())].into());
    assert!(
        matches!(success.update_checked(change().unwrap()), Ok(WriteOutcome::Applied(item)) if item.id.get() == 5)
    );
    success.commit().unwrap();
    for (rows, result) in [
        (vec![vec![Some(b"t".to_vec())]], Ok(WriteOutcome::Conflict)),
        (vec![vec![Some(b"f".to_vec())]], Ok(WriteOutcome::Missing)),
        (vec![], Err(WriteError::Lookup(FetchError::MissingScalar))),
    ] {
        let mut tx = Script([("update", vec![]), ("exists", rows)].into());
        assert_eq!(tx.update_checked(change().unwrap()), result);
        assert!(tx.0.is_empty());
    }
}

#[test]
fn checked_delete_uses_identical_sql_but_only_diagnoses_explicit_guards() -> Result<(), BuildError>
{
    let remove =
        || Owner::items()?.delete_by_key(Id::new(2).unwrap(), Item::id()?, &Id::new(5).unwrap());
    let value = Id::new(7).unwrap();
    let mut scoped = Script([("delete", vec![])].into());
    assert_eq!(
        scoped.delete_checked(remove()?.filter(Item::retired()?, &value)?),
        Ok(WriteOutcome::Missing)
    );
    scoped.commit().unwrap();

    let mut guarded = Script(
        [
            ("delete", vec![]),
            ("exists", vec![vec![Some(b"t".to_vec())]]),
        ]
        .into(),
    );
    assert_eq!(
        guarded.delete_checked(remove()?.guard(Item::retired()?, &value)?),
        Ok(WriteOutcome::Conflict)
    );
    guarded.commit().unwrap();
    Ok(())
}
