//! Run offline. The same declaration controls reads, writes and relationships.
use pack_db::{associations, model, BuildError, Id, Model, PageLimit, Text};

model! {
    pub struct Author("authors") { pub id: Id }
}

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

associations! {
    pub has_many Author::books(id) => Book::writer(author);
}

fn preview(book: &Book) -> Result<(), BuildError> {
    let insert = Book::insert()?
        .set_from(
            Book::author()?,
            Author::table()?,
            Author::id()?,
            &book.author,
        )?
        .set(Book::title()?, &book.title)?
        .set(Book::available()?, &true)?
        .set_null(Book::subtitle()?)?
        .statement()?;
    assert_eq!(insert.bindings()[3], None);
    let checkout = Book::update(Book::id()?, &book.id)?
        .filter(Book::available()?, &true)?
        .set(Book::available()?, &false)?
        .statement()?;
    println!("{}", insert.sql());
    println!("{}", checkout.sql());
    Ok(())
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
    preview(&book).unwrap();
}
