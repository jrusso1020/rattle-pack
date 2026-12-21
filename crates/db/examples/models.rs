//! Run offline. The same declaration controls reads, writes and relationships.
use pack_db::validate::{format, inclusion, range};
use pack_db::{associations, cast, model, BuildError, FieldCode, Id, Model, PageLimit, Text};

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

model! {
    pub struct Loan("loans") {
        #[validate(format("card_number", |s| s.len() == 6 && s.iter().all(u8::is_ascii_digit)))]
        pub card: Text(6),
        #[validate(range(1..=28))]
        pub days: i64,
        #[validate(inclusion(&["desk", "locker"]))]
        pub pickup: Text(6),
    }
}

fn validate_loan() {
    let form = [("card", "A12345"), ("days", "29"), ("pickup", "street")];
    let errors = cast!(Loan { card, days, pickup }, &form => (card, days, pickup)).unwrap_err();
    assert_eq!(
        errors[0].code,
        FieldCode::InvalidFormat {
            rule: "card_number"
        }
    );
    assert_eq!(errors[2].code.key(), "not_included");

    // The application chooses the language and interpolates only configured bounds.
    let message = match (errors[1].field, errors[1].code) {
        ("days", FieldCode::OutOfRange { min, max }) => format!("Elige entre {min} y {max} días."),
        _ => panic!("expected a duration error"),
    };
    assert_eq!(message, "Elige entre 1 y 28 días.");
    println!("{message}");

    let form = [("card", "001234"), ("days", "28"), ("pickup", "desk")];
    let loan = cast!(Loan { card, days, pickup }, &form => Loan { card, days, pickup }).unwrap();
    assert_eq!(loan.card.as_bytes(), b"001234");
    assert_eq!(loan.days, 28);
}

fn main() {
    validate_loan();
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
