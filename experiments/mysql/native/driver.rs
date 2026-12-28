use crate::{Connection, Error};
use crate::boundary::*;
use pack_db::{RawRows, Id};
impl Connection {
 fn prepare_bound(&mut self,sql:&str,params:&[Option<&[u8]>])->Result<(),Error>{
  if params.len()>16||mn_prepare(self.id,sql.as_bytes())!=0{return Err(Error::Statement);}
  for(i,value)in params.iter().enumerate(){let bytes=value.ok_or(Error::Unsupported)?;if mn_bind(self.id,i as u32,bytes)!=0{return Err(Error::Bindings);}}
  if mn_execute(self.id)!=0{return Err(Error::Execute);}Ok(())
 }
 pub fn execute(&mut self,sql:&str,params:&[Option<&[u8]>])->Result<(),Error>{self.prepare_bound(sql,params)}
 pub fn execute_generated(&mut self,sql:&str,params:&[Option<&[u8]>])->Result<Vec<u8>,Error>{
  self.prepare_bound(sql,params)?;let key=self.take_generated_key().ok_or(Error::Result)?;
  let bytes=key.to_string().into_bytes();Id::parse(&bytes).ok_or(Error::Result)?;Ok(bytes)
 }
 pub fn control(&mut self,action:u32)->Result<(),Error>{if self.raw_control(action){Ok(())}else{Err(Error::Execute)}}
 pub fn rows(&mut self,sql:&str,params:&[Option<&[u8]>],max:usize)->Result<RawRows,Error>{
  if max>128{return Err(Error::Result);}self.prepare_bound(sql,params)?;
  let mut data=vec![0u8;65536];let mut copied=0;
  if mn_rows(self.id,&mut data,&mut copied,max as u32)!=0{return Err(Error::Result);}data.truncate(copied);
  fn word(data:&[u8],pos:&mut usize)->Result<u32,Error>{let end=pos.checked_add(4).ok_or(Error::Result)?;let b=data.get(*pos..end).ok_or(Error::Result)?;*pos=end;Ok(u32::from_le_bytes([b[0],b[1],b[2],b[3]]))}
  let mut pos=0;let count=word(&data,&mut pos)? as usize;let cols=word(&data,&mut pos)? as usize;
  if count>max||cols>16||cols==0{return Err(Error::Result);}let mut rows=Vec::new();
  for _ in 0..count{let mut row=Vec::new();for _ in 0..cols{let n=word(&data,&mut pos)?;if n==u32::MAX{row.push(None);}else{if n>8192{return Err(Error::Result);}let end=pos.checked_add(n as usize).ok_or(Error::Result)?;row.push(Some(data.get(pos..end).ok_or(Error::Result)?.to_vec()));pos=end;}}rows.push(row);}
  if pos!=data.len(){return Err(Error::Result);}Ok(rows)
 }
}
