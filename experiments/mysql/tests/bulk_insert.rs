use pack_db::{
    model, Binary, BulkSession, BulkStatement, Database, Dialect, Id, RawRows, Session,
    WriteSession, WriteStatement,
};
model! {struct Item("public","bulk_probe"){id:Id,value:Id}}
model! {struct Missing("public","bulk_probe"){value:Id}}
model! {struct WrongSchema("missing","bulk_probe"){id:Id}}
model! {struct Blob("public","bulk_probe"){id:Id,value:Binary(8)}}
struct NoIo;
struct Tx;
impl Database for NoIo {
    type Error = String;
    type Tx = Tx;
    fn dialect(&self) -> Dialect {
        Dialect::Mysql
    }
    fn select(&self, _: &str, _: &[&[u8]], _: usize) -> Result<RawRows, String> {
        panic!("unexpected select")
    }
    fn begin(&self) -> Result<Tx, String> {
        panic!("unexpected begin")
    }
}
impl Session for Tx {
    fn select(&mut self, _: &str, _: &[&[u8]], _: usize) -> Result<RawRows, String> {
        panic!("unexpected select")
    }
    type Error = String;
    fn dialect(&self) -> Dialect {
        Dialect::Mysql
    }
    fn query(&mut self, _: &'static str, _: &[&[u8]], _: usize) -> Result<RawRows, String> {
        panic!("unexpected query")
    }
    fn commit(self) -> Result<(), String> {
        panic!("unexpected commit")
    }
    fn rollback(self) -> Result<(), String> {
        panic!("unexpected rollback")
    }
}
impl WriteSession for Tx {
    fn execute_write(&mut self, _: &WriteStatement) -> Result<RawRows, String> {
        panic!("unexpected write")
    }
}
impl BulkSession for Tx {
    fn execute_bulk(&mut self, _: &BulkStatement) -> Result<u64, String> {
        panic!("unexpected bulk")
    }
}
#[test]
fn unsupported_batches_no_io() {
    let db = NoIo;
    let id = Id::new(1).unwrap();
    assert_eq!(db.insert_all::<Item>(vec![]).unwrap(), 0);
    assert!(db
        .insert_all(vec![Item::insert().unwrap().default_values().unwrap()])
        .is_err());
    assert!(db
        .insert_all(vec![Item::insert()
            .unwrap()
            .set(Item::id().unwrap(), &id)
            .unwrap()
            .on_conflict_do_nothing(Item::id().unwrap())
            .unwrap()])
        .is_err());
    assert!(db
        .insert_all(vec![Missing::insert()
            .unwrap()
            .set(Missing::value().unwrap(), &id)
            .unwrap()])
        .is_err());
    assert!(db
        .insert_all(vec![WrongSchema::insert()
            .unwrap()
            .set(WrongSchema::id().unwrap(), &id)
            .unwrap()])
        .is_err());
    assert!(db
        .insert_all(vec![Blob::insert()
            .unwrap()
            .set(Blob::id().unwrap(), &id)
            .unwrap()
            .set(Blob::value().unwrap(), &Binary::new(&[0, 255]).unwrap())
            .unwrap()])
        .is_err());
    assert!(db
        .insert_all(vec![Item::insert()
            .unwrap()
            .set_from(
                Item::id().unwrap(),
                Item::table().unwrap(),
                Item::id().unwrap(),
                &id
            )
            .unwrap()
            .set(Item::value().unwrap(), &id)
            .unwrap()])
        .is_err());
    let mut batch = (1..=17)
        .map(|key| {
            Item::insert()
                .unwrap()
                .set(Item::id().unwrap(), &Id::new(key).unwrap())
                .unwrap()
                .set(Item::value().unwrap(), &id)
                .unwrap()
        })
        .collect::<Vec<_>>();
    batch.push(Item::insert().unwrap().default_values().unwrap());
    assert!(db.insert_all(batch).is_err());
}
#[test]
fn real_chunks_mysql_capable() {
    let rows = (1..=17)
        .map(|key| {
            Item::insert()
                .unwrap()
                .set(Item::id().unwrap(), &Id::new(key).unwrap())
                .unwrap()
                .set(Item::value().unwrap(), &Id::new(9).unwrap())
                .unwrap()
        })
        .collect();
    let chunks = pack_db::Insert::batch(rows).unwrap();
    assert_eq!(chunks.len(), 3);
    assert!(chunks
        .iter()
        .all(|chunk| chunk.supports_dialect(Dialect::Mysql)));
}
