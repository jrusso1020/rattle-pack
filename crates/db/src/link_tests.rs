use super::*;
use std::collections::VecDeque;

model! { struct Reader("readers") { id: Id } }
model! { struct Book("books") { id: Id } }
model! { struct Entry("entries") { reader: Id => "reader_id", book: Id => "book_id" } }
associations! {
    has_many Reader::entries(id) => Entry::owner(reader);
    has_many Book::readings(id) => Entry::target(book);
}

fn list() -> Through<Reader, Entry, Book> {
    Reader::entries().unwrap().through(Entry::target().unwrap())
}

fn id(n: i64) -> Id {
    Id::new(n).unwrap()
}
fn row(ids: &[i64]) -> RawRow {
    ids.iter()
        .map(|n| Some(n.to_string().into_bytes()))
        .collect()
}

#[derive(Default)]
struct Tx {
    unsupported: bool,
    reads: VecDeque<RawRows>,
    results: VecDeque<RawRows>,
    writes: Vec<String>,
}
impl Session for Tx {
    type Error = ();
    fn query(&mut self, _: &'static str, _: &[&[u8]], _: usize) -> Result<RawRows, ()> {
        panic!()
    }
    fn select(&mut self, _: &str, _: &[&[u8]], _: usize) -> Result<RawRows, ()> {
        panic!()
    }
    fn dialect(&self) -> Dialect {
        Dialect::Postgres
    }
    fn commit(self) -> Result<(), ()> {
        panic!()
    }
    fn rollback(self) -> Result<(), ()> {
        panic!()
    }
}
impl LockingSession for Tx {
    type Lock = ();
    fn lock<M: Model>(&mut self, query: Select<M>, _: ()) -> Result<Vec<M>, FetchError<()>> {
        query.fetch(|_, _, _| Ok(self.reads.pop_front().expect("unexpected read")))
    }
}
impl LinkSession for Tx {
    fn replacement_lock(&mut self) -> Result<Option<()>, ()> {
        Ok((!self.unsupported).then_some(()))
    }
}
impl WriteSession for Tx {
    fn execute_write(&mut self, stmt: &WriteStatement) -> Result<RawRows, ()> {
        self.writes.push(stmt.sql().to_owned());
        Ok(self.results.pop_front().expect("unexpected write"))
    }
}

#[test]
fn replacement_rejects_invalid_sets_and_unsupported_sessions_before_locking() {
    let mut tx = Tx::default();
    assert_eq!(
        list().replace_in(&mut tx, id(1), &[id(2), id(3), id(2)]),
        Err(ReplaceError::DuplicateTarget)
    );
    let invalid = Reader::entries().unwrap().through(Entry::owner().unwrap());
    assert_eq!(
        invalid.replace_in(&mut tx, id(1), &[]),
        Err(ReplaceError::Build(BuildError::DuplicateColumn))
    );
    tx.unsupported = true;
    assert_eq!(
        list().replace_in(&mut tx, id(1), &[]),
        Err(ReplaceError::Isolation)
    );
}

#[test]
fn reordered_and_empty_repeats_issue_no_writes() {
    for keys in [vec![id(3), id(2)], vec![]] {
        let mut tx = Tx::default();
        let existing = keys.iter().rev().map(|key| row(&[1, key.get()])).collect();
        tx.reads.extend([vec![row(&[1])], existing]);
        let changes = list().replace_in(&mut tx, id(1), &keys).unwrap();
        assert_eq!(changes.retained, keys.into_iter().rev().collect::<Vec<_>>());
        assert!(changes.added.is_empty() && changes.removed.is_empty());
        assert!(tx.writes.is_empty() && tx.reads.is_empty());
    }
}

#[test]
fn empty_requests_still_require_one_matching_owner() {
    for owners in [vec![], vec![row(&[2])], vec![row(&[1]), row(&[1])]] {
        let mut tx = Tx::default();
        tx.reads.push_back(owners);
        assert_eq!(
            list().replace_in(&mut tx, id(1), &[]),
            Err(ReplaceError::Owner)
        );
    }
}

#[test]
fn wrong_scope_duplicate_links_and_stalled_pages_fail_before_writes() {
    for links in [
        vec![row(&[2, 1])],
        vec![row(&[1, 1]), row(&[1, 1])],
        (1..=64).map(|i| row(&[1, i])).collect(),
    ] {
        let mut tx = Tx::default();
        tx.reads
            .extend([vec![row(&[1])], links, vec![row(&[1, 64])]]);
        assert_eq!(
            list().replace_in(&mut tx, id(1), &[]),
            Err(ReplaceError::InvalidLinks)
        );
    }
}

#[test]
fn only_the_difference_is_written_in_key_order_across_pages() {
    let mut tx = Tx::default();
    tx.reads.extend([
        vec![row(&[1])],
        (1..=64).map(|i| row(&[1, i])).collect(),
        vec![row(&[1, 65])],
    ]);
    tx.results.extend([vec![row(&[1, 1])], vec![row(&[1, 66])]]);
    let wanted: Vec<_> = (2..=66).rev().map(id).collect();
    let changes = list().replace_in(&mut tx, id(1), &wanted).unwrap();
    assert_eq!(changes.removed, [id(1)]);
    assert_eq!(changes.added, [id(66)]);
    assert_eq!(changes.retained, (2..=65).map(id).collect::<Vec<_>>());
    assert_eq!(tx.writes.len(), 2);
    assert!(tx.writes[0].starts_with("DELETE"));
    assert!(tx.writes[1].starts_with("INSERT"));
    assert!(tx.reads.is_empty());
}

#[test]
fn missing_or_redirected_writes_fail_even_on_successful_sql() {
    for desired in [vec![], vec![id(2)]] {
        for returned in [vec![], vec![row(&[9, 2])], vec![row(&[1, 9])]] {
            let mut tx = Tx::default();
            let current = if desired.is_empty() {
                vec![row(&[1, 2])]
            } else {
                vec![]
            };
            tx.reads.extend([vec![row(&[1])], current]);
            tx.results.push_back(returned);
            assert_eq!(
                list().replace_in(&mut tx, id(1), &desired),
                Err(ReplaceError::UnexpectedWrite)
            );
        }
    }
}
