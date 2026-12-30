use super::boundary::{Connection,mn_prepare,mn_execute};
use super::blob_boundary::{mn_bind_blob,mn_blob};
impl Connection {
 pub fn execute_blob(&mut self,sql:&[u8],value:Option<&[u8]>)->bool {
  let (bytes,null)=match value{Some(b)=>(b,0),None=>(b"".as_slice(),1)};
  if bytes.len()>4095{return false;}
  mn_prepare(self.id,sql)==0&&mn_bind_blob(self.id,0,bytes,null)==0&&mn_execute(self.id)==0
 }
 pub fn blob_scalar(&mut self,sql:&[u8])->Option<Option<Vec<u8>>> {
  if mn_prepare(self.id,sql)!=0||mn_execute(self.id)!=0{return None;}
  let mut out=vec![0u8;4095];let mut n=0;
  match mn_blob(self.id,&mut out,&mut n){0=>{if n>out.len(){return None;}out.truncate(n);Some(Some(out))},4=>Some(None),_=>None}
 }
}
