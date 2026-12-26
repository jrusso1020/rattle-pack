use pack_db::{Database, Migration};
pub fn run(path: &str) -> u8 {
    let db = match pack_sqlite::Sqlite::open(path) {
        Ok(db) => db,
        Err(e) => {
            eprintln!("SQLite open failed: {e}");
            return 1;
        }
    };
    let migrations = vec![
        Migration::new(
            1,
            "notes",
            r#"CREATE TABLE public.notes(id INTEGER PRIMARY KEY CHECK(id>0),body TEXT NOT NULL CHECK(length(CAST(body AS BLOB)) BETWEEN 1 AND 256 AND instr(body,char(0))=0 AND body NOT GLOB '*[^ -~]*' AND trim(body)<>''),version INTEGER NOT NULL DEFAULT 1 CHECK(version>0),created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%d %H:%M:%f','now') || '+00'),public_id TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(4)))||'-'||lower(hex(randomblob(2)))||'-'||lower(hex(randomblob(2)))||'-'||lower(hex(randomblob(2)))||'-'||lower(hex(randomblob(6)))))"#,
        ),
        Migration::new(
            2,
            "revisions",
            r#"CREATE TABLE public.note_revisions(note_id INTEGER NOT NULL REFERENCES notes(id),version INTEGER NOT NULL CHECK(version>0),body TEXT NOT NULL CHECK(length(CAST(body AS BLOB)) BETWEEN 1 AND 256 AND instr(body,char(0))=0 AND body NOT GLOB '*[^ -~]*' AND trim(body)<>''),PRIMARY KEY(note_id,version))"#,
        ),
    ];
    if let Err(e) = db.migrate(&migrations) {
        eprintln!("SQLite migrations failed: {e:?}");
        return 1;
    }
    super::serve_database(&db);
    0
}
