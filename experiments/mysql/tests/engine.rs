use pack_mysql_client::{Connection, Error};
#[test]
fn prepared_lifecycle_rollback_reopen() {
    let port = std::env::var("MYSQL_TEST_PORT")
        .expect("explicit disposable MYSQL_TEST_PORT required")
        .parse()
        .unwrap();
    let mut c = Connection::open(port).unwrap();
    c.execute(
        "CREATE TABLE client_items(id BIGINT PRIMARY KEY, body TEXT NULL) ENGINE=InnoDB",
        &[],
    )
    .unwrap();
    c.execute(
        "INSERT INTO client_items VALUES(?,?)",
        &[Some(b"1"), Some(b"sentinel ' ? \\ value")],
    )
    .unwrap();
    assert_eq!(
        c.scalar("SELECT body FROM client_items WHERE id=?", &[Some(b"1")])
            .unwrap(),
        Some(b"sentinel ' ? \\ value".to_vec())
    );
    assert_eq!(
        c.scalar(
            "SELECT CONCAT(?, '-', ?, '-', ?)",
            &[Some(b"second"), Some(b"first"), Some(b"second")]
        )
        .unwrap(),
        Some(b"second-first-second".to_vec())
    );
    assert_eq!(c.scalar("SELECT ?", &[None]).unwrap(), None);
    {
        let mut tx = c.begin().unwrap();
        tx.execute(
            "UPDATE client_items SET body=? WHERE id=?",
            &[Some(b"discard"), Some(b"1")],
        )
        .unwrap();
        tx.rollback().unwrap();
    }
    {
        let mut tx = c.begin().unwrap();
        tx.execute(
            "UPDATE client_items SET body=? WHERE id=?",
            &[Some(b"committed"), Some(b"1")],
        )
        .unwrap();
        tx.commit().unwrap();
    }
    {
        let mut tx = c.begin().unwrap();
        assert!(tx
            .execute("INSERT INTO client_items VALUES(?,?)", &[Some(b"1"), None])
            .is_err());
        assert_eq!(
            tx.execute("DELETE FROM client_items", &[]),
            Err(Error::Unusable)
        );
        assert_eq!(tx.commit(), Err(Error::Unusable));
    }
    {
        let mut tx = c.begin().unwrap();
        assert_eq!(
            tx.execute("CREATE TABLE must_not_commit(id INT)", &[]),
            Err(Error::Statement)
        );
        assert_eq!(tx.commit(), Err(Error::Unusable));
    }
    drop(c);
    let mut c = Connection::open(port).unwrap();
    assert_eq!(
        c.scalar("SELECT body FROM client_items WHERE id=?", &[Some(b"1")])
            .unwrap(),
        Some(b"committed".to_vec())
    );
    assert_eq!(c.scalar("SELECT ?", &[]), Err(Error::Bindings));
    c.execute("DROP TABLE client_items", &[]).unwrap();
}
