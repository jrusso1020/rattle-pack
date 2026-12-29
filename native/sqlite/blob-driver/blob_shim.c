#include "../adapter/shim.c"
/* Explicit raw BLOB path. Existing text operations retain their ABI. */
extern int sqlite3_bind_blob(sqlite3_stmt*,int,const void*,int,void(*)(void*));
extern const void *sqlite3_column_blob(sqlite3_stmt*,int);
uint32_t ps_bind_blob(uint64_t id,int index,const unsigned char *data,size_t size,int is_null){
 static const unsigned char empty=0;
 pthread_mutex_lock(&lock);int s=stmt(id),r=1;
 if(s>=0 && index>0){char name[32];snprintf(name,sizeof name,"$%d",index);int named=sqlite3_bind_parameter_index(statements[s].stmt,name);if(named)index=named;}
 if(s>=0 && !statements[s].row && size<=4095 && index>0){
  r=(is_null?sqlite3_bind_null(statements[s].stmt,index):sqlite3_bind_blob(statements[s].stmt,index,size?data:&empty,(int)size,(void(*)(void*))-1))==0?0:1;
 }pthread_mutex_unlock(&lock);return r;
}
uint32_t ps_copy_blob(uint64_t id,int column,unsigned char *out,size_t capacity,size_t *copied){
 *copied=0;pthread_mutex_lock(&lock);int s=stmt(id),r=1;
 if(s>=0 && statements[s].row && column>=0 && column<sqlite3_column_count(statements[s].stmt)){
  int type=sqlite3_column_type(statements[s].stmt,column);
  if(type==5){r=4;goto blob_end;}
  if(type!=4)goto blob_end;
  const void *bytes=sqlite3_column_blob(statements[s].stmt,column);int size=sqlite3_column_bytes(statements[s].stmt,column);
  if(size<0 || (size && !bytes))goto blob_end;
  if(size>4095 || (size_t)size>capacity){r=5;goto blob_end;}
  if(size)memcpy(out,bytes,(size_t)size);
  *copied=(size_t)size;r=0;
 }
blob_end:pthread_mutex_unlock(&lock);return r;
}
