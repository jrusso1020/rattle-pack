#include <stdint.h>
#include <stddef.h>
#include <string.h>
#include <assert.h>
#include <stdlib.h>
#include <unistd.h>
extern uint32_t ps_open(const unsigned char*,size_t,uint64_t*);extern uint32_t ps_close(uint64_t*);
extern uint32_t ps_prepare(uint64_t,const unsigned char*,size_t,uint64_t*,uint32_t);
extern uint32_t ps_bind(uint64_t,int,const unsigned char*,size_t,int);
extern uint32_t ps_step(uint64_t);extern uint32_t ps_copy(uint64_t,int,unsigned char*,size_t,size_t*);
extern uint32_t ps_finalize(uint64_t*);
static int execute(uint64_t db,const char *sql){uint64_t s=0;if(ps_prepare(db,(const unsigned char*)sql,strlen(sql),&s,0)!=0)return 1;int r=ps_step(s)==3?0:1;ps_finalize(&s);return r;}
extern uint32_t ps_in_transaction(uint64_t);
extern uint32_t ps_script(uint64_t,const unsigned char*,size_t);
extern uint32_t ps_shape(uint64_t,size_t*,size_t*);
int main(void){
 uint64_t db=0,statement=0;assert(ps_open((const unsigned char*)":memory:",8,&db)==0);
 assert(ps_in_transaction(db)==0);assert(execute(db,"BEGIN")==0);assert(ps_in_transaction(db)==1);
 const char *denied[]={"COMMIT","SAVEPOINT escape","ATTACH ':memory:' AS escape","DETACH main","PRAGMA foreign_keys=OFF"};
 for(size_t i=0;i<sizeof denied/sizeof denied[0];i++){assert(ps_prepare(db,(const unsigned char*)denied[i],strlen(denied[i]),&statement,1)==1);assert(statement==0);}
 assert(execute(db,"ROLLBACK")==0);assert(ps_in_transaction(db)==0);
 assert(execute(db,"CREATE TABLE parent(id INTEGER PRIMARY KEY)")==0);
 assert(execute(db,"CREATE TABLE child(parent_id INTEGER REFERENCES parent(id))")==0);
 assert(execute(db,"INSERT INTO child VALUES(99)")==1);
 assert(execute(db,"INSERT INTO parent VALUES(99)")==0);
 assert(execute(db,"INSERT INTO child VALUES(99)")==0);
 const char *query="SELECT $2,$1,$2,NULL";
 assert(ps_prepare(db,(const unsigned char*)query,strlen(query),&statement,0)==0);
 size_t columns=0,parameters=0;assert(ps_shape(statement,&columns,&parameters)==0&&columns==4&&parameters==2);
 assert(ps_bind(statement,1,(const unsigned char*)"alpha",5,0)==0);
 assert(ps_bind(statement,2,(const unsigned char*)"beta",4,0)==0);
 assert(ps_step(statement)==2);unsigned char out[8];size_t length=99;
 assert(ps_copy(statement,0,out,8,&length)==0&&length==4&&memcmp(out,"beta",4)==0);
 assert(ps_copy(statement,1,out,1,&length)==5&&length==0);
 assert(ps_copy(statement,3,out,8,&length)==4&&length==0);
 uint64_t stale=statement;assert(ps_finalize(&statement)==0&&statement==0);
 assert(ps_step(stale)==1);assert(ps_copy(stale,0,out,8,&length)==1&&length==0);
 assert(ps_close(&db)==0&&db==0);
 assert(ps_prepare(db,(const unsigned char*)query,strlen(query),&statement,0)==1);
 for(int i=0;i<32;i++){assert(ps_open((const unsigned char*)":memory:",8,&db)==0);assert(ps_close(&db)==0);}
 char path[]="/tmp/pack-sqlite-native-XXXXXX";int fd=mkstemp(path);assert(fd>=0);close(fd);
 assert(ps_open((const unsigned char*)path,strlen(path),&db)==0);
 assert(execute(db,"CREATE TABLE item(id INTEGER)")==0);assert(execute(db,"BEGIN")==0);assert(execute(db,"INSERT INTO item VALUES(1)")==0);
 assert(ps_close(&db)==0);assert(ps_open((const unsigned char*)path,strlen(path),&db)==0);
 const char *count="SELECT count(*) FROM item";assert(ps_prepare(db,(const unsigned char*)count,strlen(count),&statement,0)==0);assert(ps_step(statement)==2);
 assert(ps_copy(statement,0,out,8,&length)==0 && length==1 && out[0]=='0');
 stale=statement;assert(ps_close(&db)==0);assert(ps_step(stale)==1);assert(ps_finalize(&statement)==1&&statement==0);unlink(path);
 assert(ps_open((const unsigned char*)":memory:",8,&db)==0);
 const char *script="CREATE TABLE partial(id INTEGER); COMMIT";
 assert(ps_script(db,(const unsigned char*)script,strlen(script))==1);
 assert(execute(db,"BEGIN IMMEDIATE")==0);
 assert(ps_script(db,(const unsigned char*)script,strlen(script))==1);
 assert(execute(db,"ROLLBACK")==0);
 assert(execute(db,"CREATE TABLE partial(id INTEGER)")==0);
 assert(ps_close(&db)==0);
 return 0;
}
