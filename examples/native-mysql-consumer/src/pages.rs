mod ticket_pages;
use pack_db::{Database,Id,Order,PageLimit};use pack_mysql_native::Mysql;use ticket_pages::Ticket;
fn error(e:impl std::fmt::Debug)->String{format!("{e:?}")}
fn verify_pages<D:Database>(db:&D)->Result<(),String> where D::Error:std::fmt::Debug{
    let mut after = None;
    let mut all = Vec::new();
    for expected in [vec![1, 2], vec![3, 4]] {
        let mut query = Ticket::select(PageLimit::new(2).unwrap()).map_err(error)?;
        query
            .filter(Ticket::queue().map_err(error)?.eq(&Id::new(9).unwrap()))
            .map_err(error)?;
        let query = query
            .page_by(
                (
                    Ticket::priority().map_err(error)?,
                    Ticket::id().map_err(error)?,
                ),
                (Order::Asc, Order::Asc),
                after,
            )
            .map_err(error)?;
        let rows = db.all(query).map_err(error)?;
        assert_eq!(
            rows.iter().map(|r| r.id.get()).collect::<Vec<_>>(),
            expected
        );
        let last = rows.last().ok_or("missing page")?;
        after = Some((last.priority, last.id));
        all.extend(rows.into_iter().map(|r| r.id.get()));
    }
    assert_eq!(all, vec![1, 2, 3, 4]);
    Ok(())
}
fn main()->u8{if run().is_some(){0}else{1}}
fn run()->Option<()>{let port:u16=std::env::args().nth(1)?.parse().ok()?;let mode=std::env::args().nth(2)?;let db=Mysql::open(port).ok()?;if mode=="create"{ticket_pages::check(&db).ok()?;}else if mode!="verify"{return None;}verify_pages(&db).ok()?;Some(())}
