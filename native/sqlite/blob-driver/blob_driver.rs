//! Private raw transport; no shared models or public Binary capability.
use super::boundary::*;
use super::blob_boundary::*;
pub type RawRows=Vec<Vec<Option<Vec<u8>>>>;
pub enum Value<'a>{Text(Option<&'a[u8]>),Blob(Option<&'a[u8]>)}
#[derive(Clone,Copy)] pub enum Format{Text,Blob}
impl Connection {
 pub fn blob_query(&mut self,sql:&str,values:&[Value<'_>],formats:&[Format],max:usize)->Result<RawRows,String>{
  if max>128{return Err("row bound".into());}
  for v in values {match v {Value::Blob(Some(b)) if b.len()>4095=>return Err("binary limit".into()),Value::Text(Some(b)) if b.len()>8192=>return Err("text limit".into()),_=>{}}}
  let statement=self.prepare_mode(sql.as_bytes(),true).ok_or("native prepare")?;
  let mut columns=0;let mut parameters=0;
  if ps_shape(statement.id,&mut columns,&mut parameters)!=0 || columns!=formats.len() || parameters!=values.len(){return Err("native shape".into());}
  for (i,v) in values.iter().enumerate(){let i=i32::try_from(i+1).map_err(|_|"parameter index")?;let rc=match v {Value::Text(Some(b))=>ps_bind(statement.id,i,b,0),Value::Text(None)=>ps_bind(statement.id,i,&[],1),Value::Blob(Some(b))=>ps_bind_blob(statement.id,i,b,0),Value::Blob(None)=>ps_bind_blob(statement.id,i,&[],1)};if rc!=0{return Err("native bind".into());}}
  let mut rows=Vec::new();let mut used=0usize;
  loop {match ps_step(statement.id){3=>return Ok(rows),2=>{},_=>return Err("native step".into())}
   if rows.len()>=max{return Err("row cap".into());}let mut row=Vec::new();
   for (i,format) in formats.iter().enumerate(){let remaining=1048576usize.checked_sub(used).ok_or("byte cap")?;let cap=remaining.min(match format{Format::Blob=>4095,Format::Text=>8192});let mut bytes=vec![0u8;cap];let mut copied=0;let i=i32::try_from(i).map_err(|_|"column")?;
    let rc=match format{Format::Blob=>ps_copy_blob(statement.id,i,&mut bytes,&mut copied),Format::Text=>ps_copy(statement.id,i,&mut bytes,&mut copied)};
    match rc{4=>row.push(None),0=>{bytes.truncate(copied);used=used.checked_add(copied).ok_or("byte overflow")?;if used>1048576{return Err("byte cap".into());}row.push(Some(bytes));},_=>return Err("native copy".into())}
   }rows.push(row);
  }
 }
}
