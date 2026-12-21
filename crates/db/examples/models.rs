//! Run offline. The same declaration controls projection, decoding and filters.
use pack_db::{model, Id, Model, PageLimit, Text};

model! {
    #[derive(Clone)]
    pub struct Book("books") {
        pub id: Id,
        pub author: Id => "author_id",
        pub title: Text(128),
        pub available: bool,
        pub subtitle: Option<Text>(128),
    }
}

fn main() {
    let book = Book::from_row(&[
        Some(b"1".to_vec()),
        Some(b"7".to_vec()),
        Some(b"The Left Hand of Darkness".to_vec()),
        Some(b"t".to_vec()),
        None,
    ])
    .unwrap();
    let mut query = Book::select(PageLimit::new(10).unwrap()).unwrap();
    query.eq(&Book::author().unwrap(), &book.author).unwrap();
    assert_eq!(book.author.get(), 7);
    assert!(book.available);
    assert!(book.subtitle.is_none());
    println!("{}", query.sql());
}
