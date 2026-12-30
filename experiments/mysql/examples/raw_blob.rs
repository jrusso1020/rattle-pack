use pack_mysql_client::{raw_blob::RawParam, Connection, Error};
fn main() {
    let mode = std::env::args().nth(1).unwrap();
    let mut c = Connection::open(3306).unwrap();
    if mode == "create" {
        c.execute("CREATE TABLE raw_blobs(id INTEGER PRIMARY KEY,payload BLOB,label TEXT COLLATE utf8mb4_bin)",&[]).unwrap();
        for (id, value) in [
            (1, Some(vec![0, 255, 128, 0])),
            (2, Some(vec![])),
            (3, None),
        ] {
            c.execute_raw(
                "INSERT INTO raw_blobs VALUES(?,?,?)",
                &[
                    RawParam::Text(Some(id.to_string().into_bytes())),
                    RawParam::Blob(value),
                    RawParam::Text(Some(br"\x00ff".to_vec())),
                ],
            )
            .unwrap();
        }
        let mut tx = c.begin().unwrap();
        tx.execute_raw(
            "INSERT INTO raw_blobs VALUES(4,?,'rollback')",
            &[RawParam::Blob(Some(vec![255]))],
        )
        .unwrap();
        tx.rollback().unwrap();
        assert_eq!(
            c.execute_raw(
                "INSERT INTO raw_blobs VALUES(5,?,'bound')",
                &[RawParam::Blob(Some(vec![0; 4096]))]
            ),
            Err(Error::Bindings)
        );
    } else {
        assert_eq!(mode, "verify");
    }
    c.execute(
        "INSERT INTO raw_blobs VALUES(8,REPEAT(0x00,4096),'large')",
        &[],
    )
    .unwrap();
    assert_eq!(
        c.blob_scalar("SELECT payload FROM raw_blobs WHERE id=8", &[]),
        Err(Error::Result)
    );
    c.execute("DELETE FROM raw_blobs WHERE id=8", &[]).unwrap();
    for (id, want) in [
        (1, Some(vec![0, 255, 128, 0])),
        (2, Some(vec![])),
        (3, None),
    ] {
        assert_eq!(
            c.blob_scalar(&format!("SELECT payload FROM raw_blobs WHERE id={id}"), &[])
                .unwrap(),
            want
        );
    }
    assert_eq!(
        c.scalar("SELECT COUNT(*) FROM raw_blobs", &[]).unwrap(),
        Some(b"3".to_vec())
    );
    assert_eq!(
        c.scalar("SELECT label FROM raw_blobs WHERE id=1", &[])
            .unwrap(),
        Some(br"\x00ff".to_vec())
    );
    assert_eq!(
        c.blob_scalar("SELECT label FROM raw_blobs WHERE id=1", &[]),
        Err(Error::Result)
    );
    assert_eq!(
        c.scalar("SELECT HEX(payload) FROM raw_blobs WHERE id=1", &[])
            .unwrap(),
        Some(b"00FF8000".to_vec())
    );
    assert_eq!(
        c.scalar(
            "SELECT OCTET_LENGTH(payload) FROM raw_blobs WHERE id=2",
            &[]
        )
        .unwrap(),
        Some(b"0".to_vec())
    );
    assert_eq!(
        c.scalar(
            "SELECT OCTET_LENGTH(payload) FROM raw_blobs WHERE id=3",
            &[]
        )
        .unwrap(),
        None
    );
    println!("PASS raw BLOB {mode}");
}
