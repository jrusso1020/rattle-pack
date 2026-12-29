mod decimal_values;
mod scalar_values;
use pack_mysql_native::Mysql;
fn main()->u8{if run().is_some(){0}else{1}}
fn run()->Option<()>{
 let port=std::env::args().nth(1)?.parse().ok()?;let mode=std::env::args().nth(2)?;
 let db=Mysql::open(port).ok()?;
 if mode=="create"{scalar_values::check(&db).ok()?;decimal_values::check(&db).ok()?;}else if mode!="verify"{return None;}
 scalar_values::verify(&db).ok()?;decimal_values::verify(&db).ok()?;Some(())
}
