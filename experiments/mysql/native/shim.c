/* Opt-in trusted registry bridge around the existing vetted Connector/C layer. */
#include <stdint.h>
#include <stddef.h>
#include <string.h>
#include <pthread.h>
extern void *pm_open(unsigned int);extern void pm_close(void*);
extern void *pm_prepare(void*,const unsigned char*,unsigned long);extern void pm_finalize(void*);
extern unsigned int pm_params(void*);extern int pm_bind(void*,unsigned int,const unsigned char*,unsigned long,int);
extern unsigned long long pm_insert_id(void*);extern unsigned long long pm_affected_rows(void*);
extern int pm_execute(void*);extern int pm_scalar(void*,unsigned char*,unsigned long,unsigned long*,int*);extern int pm_control(void*,int);
static pthread_mutex_t lock=PTHREAD_MUTEX_INITIALIZER;
static struct {uint64_t id;void *connection,*statement;uint64_t key,affected;int metadata_ready,insert_sql;unsigned char binds[16][8192];} slots[8];
static uint64_t next=1;
static int find(uint64_t id){for(int i=0;i<8;i++)if(id&&slots[i].id==id)return i;return -1;}
uint32_t mn_open(uint32_t port,uint64_t*out){*out=0;pthread_mutex_lock(&lock);uint32_t r=1;
 for(int i=0;i<8;i++)if(!slots[i].id){if(next==UINT64_MAX)break;void*c=pm_open(port);if(!c)break;slots[i].connection=c;slots[i].id=next++;*out=slots[i].id;r=0;break;}
 pthread_mutex_unlock(&lock);return r;}
uint32_t mn_close(uint64_t*out){pthread_mutex_lock(&lock);int i=find(*out);uint32_t r=1;if(i>=0){if(slots[i].statement)pm_finalize(slots[i].statement);pm_close(slots[i].connection);memset(&slots[i],0,sizeof slots[i]);r=0;}*out=0;pthread_mutex_unlock(&lock);return r;}
uint32_t mn_prepare(uint64_t id,const unsigned char*sql,size_t n){pthread_mutex_lock(&lock);int i=find(id);uint32_t r=1;
 if(i>=0){slots[i].metadata_ready=0;slots[i].insert_sql=0;}
 if(i>=0&&n<=8192&&!memchr(sql,0,n)){if(slots[i].statement)pm_finalize(slots[i].statement);slots[i].statement=pm_prepare(slots[i].connection,sql,n);if(slots[i].statement){if(pm_params(slots[i].statement)<=16){slots[i].insert_sql=n>=12&&!memcmp(sql,"INSERT INTO ",12);r=0;}else{pm_finalize(slots[i].statement);slots[i].statement=NULL;}}}
 pthread_mutex_unlock(&lock);return r;}
uint32_t mn_bind(uint64_t id,uint32_t index,const unsigned char*v,size_t n){pthread_mutex_lock(&lock);int i=find(id);uint32_t r=1;
 if(i>=0)slots[i].metadata_ready=0;
 if(i>=0&&slots[i].statement&&index<pm_params(slots[i].statement)&&n<=8192){memcpy(slots[i].binds[index],v,n);r=pm_bind(slots[i].statement,index,slots[i].binds[index],n,0)?1:0;}
 pthread_mutex_unlock(&lock);return r;}
uint32_t mn_execute(uint64_t id){pthread_mutex_lock(&lock);int i=find(id);uint32_t r=1;
 if(i>=0){slots[i].metadata_ready=0;if(slots[i].statement&&!pm_execute(slots[i].statement)){r=0;if(slots[i].insert_sql){slots[i].key=pm_insert_id(slots[i].statement);slots[i].affected=pm_affected_rows(slots[i].statement);slots[i].metadata_ready=1;}}}
 pthread_mutex_unlock(&lock);return r;}
/* Consume metadata captured immediately from the successful prepared statement. */
uint32_t mn_insert_metadata(uint64_t id,uint64_t*out){*out=0;pthread_mutex_lock(&lock);int i=find(id);uint32_t r=1;
 if(i>=0){if(slots[i].metadata_ready&&slots[i].affected==1&&slots[i].key>0&&slots[i].key<=INT64_MAX){*out=slots[i].key;r=0;}slots[i].metadata_ready=0;}
 pthread_mutex_unlock(&lock);return r;}
uint32_t mn_scalar(uint64_t id,unsigned char*out,size_t cap,size_t*copied){*copied=0;pthread_mutex_lock(&lock);int i=find(id);uint32_t r=1;unsigned long n=0;int null=0;
 if(i>=0&&slots[i].statement&&cap<=8192&&!pm_scalar(slots[i].statement,out,cap,&n,&null)&&!null&&n<=cap){*copied=n;r=0;}
 pthread_mutex_unlock(&lock);return r;}
uint32_t mn_control(uint64_t id,uint32_t action){pthread_mutex_lock(&lock);int i=find(id);if(i>=0)slots[i].metadata_ready=0;uint32_t r=i>=0&&action<=2&&!pm_control(slots[i].connection,action)?0:1;pthread_mutex_unlock(&lock);return r;}
/* One bounded owned row copy. Wire: rows:u32, columns:u32, then len:u32/data;
 * UINT32_MAX denotes NULL. Failure publishes zero copied bytes. */
extern void *pm_rows_open(void*);extern void pm_rows_close(void*);extern unsigned int pm_columns(void*);extern int pm_next(void*);extern unsigned long pm_length(void*,unsigned int);extern int pm_null(void*,unsigned int);extern int pm_copy_column(void*,unsigned int,unsigned char*,unsigned long);
static void word(unsigned char*p,uint32_t n){for(int j=0;j<4;j++)p[j]=(unsigned char)(n>>(j*8));}
uint32_t mn_rows(uint64_t id,unsigned char*out,size_t cap,size_t*copied,uint32_t max){
 *copied=0;pthread_mutex_lock(&lock);int i=find(id);uint32_t result=1;void*rows=NULL;
 if(i<0||!slots[i].statement||cap<8||cap>65536||max>128)goto done;
 rows=pm_rows_open(slots[i].statement);if(!rows)goto done;unsigned int cols=pm_columns(rows);if(!cols||cols>16)goto done;
 size_t used=8;uint32_t count=0;int status;
 while((status=pm_next(rows))==1){if(count>=max)goto done;
  for(unsigned int c=0;c<cols;c++){if(cap-used<4)goto done;int null=pm_null(rows,c);unsigned long n=pm_length(rows,c);if(!null&&(n>8192||n>cap-used-4))goto done;word(out+used,null?UINT32_MAX:(uint32_t)n);used+=4;if(!null){if(pm_copy_column(rows,c,out+used,n))goto done;used+=n;}}
  count++;
 }
 if(status!=0)goto done;
 word(out,count);word(out+4,cols);*copied=used;result=0;
done:if(rows)pm_rows_close(rows);pthread_mutex_unlock(&lock);return result;
}


extern int pm_bind_blob(void*,unsigned int,const unsigned char*,unsigned long,int);
extern int pm_blob_scalar(void*,unsigned char*,unsigned long,unsigned long*,int*);
uint32_t mn_bind_blob(uint64_t id,uint32_t index,const unsigned char*v,size_t n,uint32_t null){pthread_mutex_lock(&lock);int i=find(id);uint32_t r=1;if(i>=0&&slots[i].statement&&index<16&&n<=4095&&null<=1){if(n)memcpy(slots[i].binds[index],v,n);r=pm_bind_blob(slots[i].statement,index,slots[i].binds[index],n,null)?1:0;}pthread_mutex_unlock(&lock);return r;}
uint32_t mn_blob(uint64_t id,unsigned char*out,size_t cap,size_t*copied){*copied=0;pthread_mutex_lock(&lock);int i=find(id);uint32_t r=1;unsigned long n=0;int null=0;if(i>=0&&slots[i].statement&&cap<=4095&&!pm_blob_scalar(slots[i].statement,out,cap,&n,&null)&&n<=cap){*copied=n;r=null?4:0;}pthread_mutex_unlock(&lock);return r;}

extern int pm_tx_active(void*);
uint32_t mn_tx_active(uint64_t id){pthread_mutex_lock(&lock);int i=find(id);uint32_t r=2;
 if(i>=0){if(slots[i].statement){pm_finalize(slots[i].statement);slots[i].statement=NULL;}
 slots[i].metadata_ready=0;slots[i].insert_sql=0;
 int state=pm_tx_active(slots[i].connection);if(state==0||state==1)r=(uint32_t)state;}
 pthread_mutex_unlock(&lock);return r;}

extern int pm_savepoint(void*,unsigned int,unsigned long long);
uint32_t mn_savepoint(uint64_t id,uint32_t action,uint64_t mark){
 pthread_mutex_lock(&lock);int i=find(id);uint32_t result=2;
 if(i>=0&&action<=2&&mark>0){
 if(slots[i].statement){pm_finalize(slots[i].statement);slots[i].statement=NULL;}
 slots[i].metadata_ready=0;slots[i].insert_sql=0;
 int status=pm_savepoint(slots[i].connection,action,(unsigned long long)mark);
 if(status>=0&&status<=2)result=(uint32_t)status;
 }pthread_mutex_unlock(&lock);return result;
}

extern int pm_execute_count(void*,unsigned long long*);
uint32_t mn_execute_count(uint64_t id,uint64_t*out){*out=0;pthread_mutex_lock(&lock);int i=find(id);uint32_t result=1;
 if(i>=0){slots[i].metadata_ready=0;slots[i].insert_sql=0;slots[i].key=0;slots[i].affected=0;
 unsigned long long n=0;if(slots[i].statement&&pm_tx_active(slots[i].connection)==1&&!pm_execute_count(slots[i].statement,&n)&&n<=16&&pm_tx_active(slots[i].connection)==1){*out=(uint64_t)n;result=0;}}
 pthread_mutex_unlock(&lock);return result;}
