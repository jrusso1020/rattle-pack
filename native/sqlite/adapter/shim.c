#include <stdio.h>
#include <stdint.h>
#include <stddef.h>
#include <stdlib.h>
#include <string.h>
#include <pthread.h>
typedef struct sqlite3 sqlite3;
typedef struct sqlite3_stmt sqlite3_stmt;
extern int sqlite3_open(const char*,sqlite3**);
extern int sqlite3_close(sqlite3*);
extern int sqlite3_prepare_v2(sqlite3*,const char*,int,sqlite3_stmt**,const char**);
extern int sqlite3_bind_text(sqlite3_stmt*,int,const char*,int,void(*)(void*));
extern int sqlite3_bind_parameter_index(sqlite3_stmt*,const char*);
extern int sqlite3_bind_null(sqlite3_stmt*,int);
extern int sqlite3_step(sqlite3_stmt*);
extern int sqlite3_stmt_readonly(sqlite3_stmt*);
extern long long sqlite3_changes64(sqlite3*);
extern int sqlite3_column_count(sqlite3_stmt*);
extern int sqlite3_column_type(sqlite3_stmt*,int);
extern const unsigned char *sqlite3_column_text(sqlite3_stmt*,int);
extern int sqlite3_column_bytes(sqlite3_stmt*,int);
extern int sqlite3_finalize(sqlite3_stmt*);
extern int sqlite3_exec(sqlite3*,const char*,void*,void*,char**);
/* Process-local registry. IDs never reused; all access serialized. No pointer ABI. */
static pthread_mutex_t lock=PTHREAD_MUTEX_INITIALIZER;
static uint64_t next=1;
static struct {uint64_t id;sqlite3 *db;} connections[8];
static struct {uint64_t id,owner;sqlite3_stmt *stmt;int row,scoped,changes_valid;uint64_t changes;} statements[16];
static int conn(uint64_t id){for(int i=0;i<8;i++)if(id && connections[i].id==id)return i;return -1;}
static int stmt(uint64_t id){for(int i=0;i<16;i++)if(id && statements[i].id==id)return i;return -1;}
static uint64_t fresh(void){if(next==UINT64_MAX)return 0;return next++;}
/* Status: 0 OK, 1 error, 2 ROW, 3 DONE, 4 NULL, 5 insufficient capacity. */
uint32_t ps_open(const unsigned char *path,size_t path_size,uint64_t *out){
 int r=1;pthread_mutex_lock(&lock);
 if(*out||path_size>65536||memchr(path,0,path_size))goto end;
 char *filename=malloc(path_size+1);if(!filename)goto end;memcpy(filename,path,path_size);filename[path_size]=0;
 for(int i=0;i<8;i++)if(!connections[i].id){
  sqlite3 *db=NULL;uint64_t id=fresh();if(!id)break;
  if(sqlite3_open(filename,&db)!=0){if(db)sqlite3_close(db);break;}
  if(sqlite3_exec(db,"PRAGMA foreign_keys=ON",NULL,NULL,NULL)!=0){sqlite3_close(db);break;}
  connections[i].id=id;connections[i].db=db;*out=id;r=0;break;
 }
free(filename);
end:pthread_mutex_unlock(&lock);return r;
}
uint32_t ps_close(uint64_t *id){
 pthread_mutex_lock(&lock);int c=conn(*id),r=1;
 if(c>=0){for(int i=0;i<16;i++)if(statements[i].owner==*id){sqlite3_finalize(statements[i].stmt);memset(&statements[i],0,sizeof statements[i]);}
 r=sqlite3_close(connections[c].db)==0?0:1;if(!r){memset(&connections[c],0,sizeof connections[c]);*id=0;}}
 pthread_mutex_unlock(&lock);return r;
}
extern int sqlite3_set_authorizer(sqlite3*,int(*)(void*,int,const char*,const char*,const char*,const char*),void*);
static int migration_guard(void*,int,const char*,const char*,const char*,const char*);
uint32_t ps_prepare(uint64_t owner,const unsigned char *sql,size_t size,uint64_t *out,uint32_t scoped){
 int r=1;pthread_mutex_lock(&lock);int c=conn(owner);if(c<0||*out||size>1048576||memchr(sql,0,size))goto end;
 if(scoped && sqlite3_set_authorizer(connections[c].db,migration_guard,NULL)!=0)goto end;
 char *copy=malloc(size+1);if(!copy)goto end;memcpy(copy,sql,size);copy[size]=0;
 for(int i=0;i<16;i++)if(!statements[i].id){sqlite3_stmt *s=NULL;const char *tail=NULL;uint64_t id=fresh();
  if(!id||sqlite3_prepare_v2(connections[c].db,copy,-1,&s,&tail)!=0){if(s)sqlite3_finalize(s);break;}
  while(*tail==' '||*tail=='\n'||*tail=='\r'||*tail=='\t')tail++;
  if(!s||*tail){if(s)sqlite3_finalize(s);break;}
  statements[i].id=id;statements[i].owner=owner;statements[i].stmt=s;statements[i].scoped=scoped!=0;*out=id;r=0;break;
 }free(copy);
end:if(c>=0 && scoped)sqlite3_set_authorizer(connections[c].db,NULL,NULL);pthread_mutex_unlock(&lock);return r;
}
uint32_t ps_bind(uint64_t id,int index,const unsigned char *data,size_t size,int is_null){
 pthread_mutex_lock(&lock);int s=stmt(id),r=1;if(s>=0){statements[s].changes_valid=0;statements[s].changes=0;}
 if(s>=0 && index>0){char name[32];snprintf(name,sizeof name,"$%d",index);int named=sqlite3_bind_parameter_index(statements[s].stmt,name);if(named)index=named;}
 if(s>=0 && !statements[s].row && size<=8192 && index>0){
  r=(is_null?sqlite3_bind_null(statements[s].stmt,index):sqlite3_bind_text(statements[s].stmt,index,(const char*)data,(int)size,(void(*)(void*))-1))==0?0:1;
 }pthread_mutex_unlock(&lock);return r;
}
uint32_t ps_step(uint64_t id){pthread_mutex_lock(&lock);int s=stmt(id),r=1;if(s>=0){statements[s].changes_valid=0;statements[s].changes=0;int c=conn(statements[s].owner);if(c>=0){sqlite3 *db=connections[c].db;int allowed=!statements[s].scoped || sqlite3_set_authorizer(db,migration_guard,NULL)==0;if(allowed){int rc=sqlite3_step(statements[s].stmt);statements[s].row=rc==100;r=rc==100?2:rc==101?3:1;if(rc==101&&sqlite3_column_count(statements[s].stmt)==0&&!sqlite3_stmt_readonly(statements[s].stmt)){long long n=sqlite3_changes64(db);if(n>=0&&n<=16){statements[s].changes=(uint64_t)n;statements[s].changes_valid=1;}}}if(statements[s].scoped)sqlite3_set_authorizer(db,NULL,NULL);}}pthread_mutex_unlock(&lock);return r;}
uint32_t ps_copy(uint64_t id,int column,unsigned char *out,size_t capacity,size_t *copied){
 *copied=0;pthread_mutex_lock(&lock);int s=stmt(id),r=1;
 if(s>=0 && statements[s].row && column>=0 && column<sqlite3_column_count(statements[s].stmt)){
  if(sqlite3_column_type(statements[s].stmt,column)==5){r=4;goto end;}
  const unsigned char *bytes=sqlite3_column_text(statements[s].stmt,column);int size=sqlite3_column_bytes(statements[s].stmt,column);
  if(!bytes||size<0)goto end;
  if((size_t)size>capacity){r=5;goto end;}
  if(size)memcpy(out,bytes,(size_t)size);
  *copied=(size_t)size;r=0;
 }
end:pthread_mutex_unlock(&lock);return r;
}
uint32_t ps_finalize(uint64_t *id){pthread_mutex_lock(&lock);int s=stmt(*id),r=1;if(s>=0){r=sqlite3_finalize(statements[s].stmt)==0?0:1;memset(&statements[s],0,sizeof statements[s]);}*id=0;pthread_mutex_unlock(&lock);return r;}
extern int sqlite3_set_authorizer(sqlite3*,int(*)(void*,int,const char*,const char*,const char*,const char*),void*);
static int migration_guard(void *context,int action,const char *a,const char *b,const char *c,const char *d){
 (void)context;(void)a;(void)b;(void)c;(void)d;
 return action==19||action==22||action==24||action==25||action==32?1:0;
}
uint32_t ps_migrate(uint64_t owner,const unsigned char *sql,size_t size){
 pthread_mutex_lock(&lock);int c=conn(owner),result=1;
 if(c<0||size>1048576||memchr(sql,0,size))goto end;
 char *copy=malloc(size+1);if(!copy)goto end;memcpy(copy,sql,size);copy[size]=0;
 sqlite3 *db=connections[c].db;
 if(sqlite3_exec(db,"BEGIN IMMEDIATE",NULL,NULL,NULL)!=0){free(copy);goto end;}
 int installed=sqlite3_set_authorizer(db,migration_guard,NULL)==0;
 int rc=installed?sqlite3_exec(db,copy,NULL,NULL,NULL):1;
 sqlite3_set_authorizer(db,NULL,NULL);free(copy);
 if(rc==0 && sqlite3_exec(db,"COMMIT",NULL,NULL,NULL)==0)result=0;
 else sqlite3_exec(db,"ROLLBACK",NULL,NULL,NULL);
end:pthread_mutex_unlock(&lock);return (uint32_t)result;
}

extern int sqlite3_bind_parameter_count(sqlite3_stmt*);
extern int sqlite3_bind_parameter_index(sqlite3_stmt*,const char*);
extern int sqlite3_get_autocommit(sqlite3*);
uint32_t ps_shape(uint64_t id,size_t *columns,size_t *parameters){
 *columns=0;*parameters=0;pthread_mutex_lock(&lock);int s=stmt(id),r=1;
 if(s>=0){int c=sqlite3_column_count(statements[s].stmt),p=sqlite3_bind_parameter_count(statements[s].stmt);if(c>=0&&c<=128&&p>=0&&p<=32766){*columns=(size_t)c;*parameters=(size_t)p;r=0;}}
 pthread_mutex_unlock(&lock);return (uint32_t)r;
}
uint32_t ps_script(uint64_t id,const unsigned char *sql,size_t size){
 pthread_mutex_lock(&lock);int c=conn(id),r=1;
 if(c>=0&&size<=1048576&&!memchr(sql,0,size)&&!sqlite3_get_autocommit(connections[c].db)){
  char *copy=malloc(size+1);if(copy){memcpy(copy,sql,size);copy[size]=0;sqlite3 *db=connections[c].db;
   if(sqlite3_set_authorizer(db,migration_guard,NULL)==0){r=sqlite3_exec(db,copy,NULL,NULL,NULL)==0?0:1;sqlite3_set_authorizer(db,NULL,NULL);}free(copy);
  }
 }
 pthread_mutex_unlock(&lock);return (uint32_t)r;
}

uint32_t ps_in_transaction(uint64_t id){pthread_mutex_lock(&lock);int c=conn(id);uint32_t active=c>=0 && !sqlite3_get_autocommit(connections[c].db);pthread_mutex_unlock(&lock);return active;}
/* Explicit raw BLOB path. Existing text operations retain their ABI. */
extern int sqlite3_bind_blob(sqlite3_stmt*,int,const void*,int,void(*)(void*));
extern const void *sqlite3_column_blob(sqlite3_stmt*,int);
uint32_t ps_bind_blob(uint64_t id,int index,const unsigned char *data,size_t size,int is_null){
 static const unsigned char empty=0;
 pthread_mutex_lock(&lock);int s=stmt(id),r=1;if(s>=0){statements[s].changes_valid=0;statements[s].changes=0;}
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

/* Bounded captured SQLite changes counter, not a proof of SQL semantics.
 * Adapter admission restricts this metadata to validated plain INSERT chunks. */
uint32_t ps_changes(uint64_t id,uint64_t*out){*out=0;pthread_mutex_lock(&lock);int s=stmt(id),r=1;
 if(s>=0&&statements[s].changes_valid&&statements[s].changes<=16){*out=statements[s].changes;r=0;}
 pthread_mutex_unlock(&lock);return r;}
