mod boundary;
mod blob_boundary;
mod blob_driver;
use boundary::{Connection,ps_step};
use blob_driver::{Value,Format};
fn exec(c:&mut Connection,sql:&str){let s=c.prepare_mode(sql.as_bytes(),false).unwrap();assert_eq!(ps_step(s.id),3);}
fn main(){
 let path=std::env::args().nth(1).unwrap();let mut db=Connection::open(path.as_bytes()).unwrap();exec(&mut db,"CREATE TABLE b(id INTEGER PRIMARY KEY,v BLOB,t TEXT)");
 for (id,value) in [("1",Some(&[0,255,128,0][..])),("2",Some(&[][..])),("3",None)] {
  db.blob_query("INSERT INTO b VALUES(?1,?2,?3)",&[Value::Text(Some(id.as_bytes())),Value::Blob(value),Value::Text(Some(br"\x00ff"))],&[],0).unwrap();
 }
 exec(&mut db,"BEGIN");db.blob_query("INSERT INTO b VALUES(4,?1,'rollback')",&[Value::Blob(Some(&[255]))],&[],0).unwrap();exec(&mut db,"ROLLBACK");drop(db);
 let mut db=Connection::open(path.as_bytes()).unwrap();let rows=db.blob_query("SELECT v,t FROM b ORDER BY id",&[],&[Format::Blob,Format::Text],3).unwrap();assert_eq!(rows.len(),3);assert_eq!(rows[0][0],Some(vec![0,255,128,0]));assert_eq!(rows[1][0],Some(vec![]));assert_eq!(rows[2][0],None);for row in rows{assert_eq!(row[1],Some(br"\x00ff".to_vec()));}
 let rows=db.blob_query("SELECT typeof(v),hex(v),length(v) FROM b ORDER BY id",&[],&[Format::Text,Format::Text,Format::Text],3).unwrap();assert_eq!(rows[0],vec![Some(b"blob".to_vec()),Some(b"00FF8000".to_vec()),Some(b"4".to_vec())]);assert_eq!(rows[1],vec![Some(b"blob".to_vec()),Some(vec![]),Some(b"0".to_vec())]);assert_eq!(rows[2],vec![Some(b"null".to_vec()),Some(vec![]),None]);assert!(db.blob_query("SELECT t FROM b",&[],&[Format::Blob],3).is_err());
 assert!(db.blob_query("INSERT INTO b VALUES(4,?1,'too big')",&[Value::Blob(Some(&vec![0;4096]))],&[],0).is_err());
 exec(&mut db,"BEGIN");exec(&mut db,"INSERT INTO b VALUES(4,zeroblob(4096),'too big')");assert!(db.blob_query("SELECT v FROM b WHERE id=4",&[],&[Format::Blob],1).is_err());exec(&mut db,"ROLLBACK");
 exec(&mut db,"CREATE TABLE big(v BLOB)");for _ in 0..5{exec(&mut db,"INSERT INTO big VALUES(zeroblob(4095))");}
 let cols=vec!["v";64].join(",");let formats=vec![Format::Blob;64];let sql=format!("SELECT {cols} FROM big LIMIT 4");assert_eq!(db.blob_query(&sql,&[],&formats,4).unwrap().len(),4);let sql=format!("SELECT {cols} FROM big");assert!(db.blob_query(&sql,&[],&formats,5).is_err());

}
