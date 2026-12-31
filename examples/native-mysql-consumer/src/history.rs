mod ticket_edits;use pack_mysql_native::Mysql;
fn main()->u8{if run().is_some(){0}else{1}}
fn run()->Option<()>{let port:u16=std::env::args().nth(1)?.parse().ok()?;let mode=std::env::args().nth(2)?;let db=Mysql::open(port).ok()?;if mode=="create"{ticket_edits::check(&db).ok()?;ticket_edits::race_checks(&db,false).ok()?;}else if mode!="verify"{return None;}ticket_edits::verify(&db).ok()?;Some(())}
