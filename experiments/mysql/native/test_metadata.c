/* Pure registry-state test: fake Connector operations, no SQL semantics claim. */
#include <assert.h>
#include <stdint.h>
#include <stddef.h>
#include <string.h>
static unsigned long long key=17,count=1;static int fail=0,metadata_reads=0;
void *pm_open(unsigned int p){(void)p;return (void*)1;}void pm_close(void*p){(void)p;}
void *pm_prepare(void*p,const unsigned char*s,unsigned long n){(void)p;(void)s;(void)n;return (void*)2;}void pm_finalize(void*p){(void)p;}
unsigned int pm_params(void*p){(void)p;return 0;}int pm_bind(void*p,unsigned int i,const unsigned char*v,unsigned long n,int null){(void)p;(void)i;(void)v;(void)n;(void)null;return 0;}
int pm_execute(void*p){(void)p;return fail;}unsigned long long pm_insert_id(void*p){(void)p;metadata_reads++;return key;}unsigned long long pm_affected_rows(void*p){(void)p;return count;}int pm_control(void*p,int a){(void)p;(void)a;return 0;}
extern uint32_t mn_open(uint32_t,uint64_t*),mn_close(uint64_t*),mn_prepare(uint64_t,const unsigned char*,size_t),mn_execute(uint64_t),mn_insert_metadata(uint64_t,uint64_t*),mn_control(uint64_t,uint32_t);
static void insert(uint64_t id){const char*s="INSERT INTO t () VALUES ()";assert(mn_prepare(id,(const unsigned char*)s,strlen(s))==0);}
int main(void){uint64_t id=0,out=0;assert(mn_open(1,&id)==0);assert(mn_insert_metadata(id,&out)==1&&out==0);
 insert(id);assert(mn_execute(id)==0);assert(metadata_reads==1);key=9000;assert(mn_insert_metadata(id,&out)==0&&out==17);assert(mn_insert_metadata(id,&out)==1&&out==0);
 for(int i=0;i<4;i++){key=i==0?0:i==1?UINT64_MAX:17;count=i==2?0:i==3?2:1;insert(id);assert(mn_execute(id)==0);assert(mn_insert_metadata(id,&out)==1&&out==0);}
 key=INT64_MAX;count=1;insert(id);assert(mn_execute(id)==0);assert(mn_insert_metadata(id,&out)==0&&out==INT64_MAX);
 insert(id);assert(mn_execute(id)==0);assert(mn_control(id,2)==0);assert(mn_insert_metadata(id,&out)==1&&out==0);
 insert(id);assert(mn_execute(id)==0);fail=1;assert(mn_execute(id)==1);assert(mn_insert_metadata(id,&out)==1&&out==0);fail=0;
 insert(id);assert(mn_execute(id)==0);assert(mn_prepare(id,(const unsigned char*)"SELECT 1",8)==0);assert(mn_insert_metadata(id,&out)==1&&out==0);assert(mn_execute(id)==0);assert(mn_insert_metadata(id,&out)==1&&out==0);
 uint64_t stale=id;assert(mn_close(&id)==0);assert(mn_insert_metadata(stale,&out)==1&&out==0);return 0;}
