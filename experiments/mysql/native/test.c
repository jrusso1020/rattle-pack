#include <assert.h>
#include <stdint.h>
#include <stddef.h>
#include <stdlib.h>
#include <string.h>
extern uint32_t mn_open(uint32_t,uint64_t*),mn_close(uint64_t*),mn_prepare(uint64_t,const unsigned char*,size_t),mn_bind(uint64_t,uint32_t,const unsigned char*,size_t),mn_execute(uint64_t),mn_scalar(uint64_t,unsigned char*,size_t,size_t*);
int main(int argc,char**argv){assert(argc==2);uint64_t id=0;assert(mn_open((uint32_t)strtoul(argv[1],0,10),&id)==0&&id);const char*q="SELECT ?";assert(mn_prepare(id,(const unsigned char*)q,strlen(q))==0);unsigned char v[]="17";assert(mn_bind(id,0,v,2)==0);v[0]='9';assert(mn_bind(id,16,v,2)==1);assert(mn_execute(id)==0);unsigned char out[8];size_t copied=99;assert(mn_scalar(id,out,8,&copied)==0&&copied==2&&memcmp(out,"17",2)==0);uint64_t stale=id;assert(mn_close(&id)==0&&id==0);assert(mn_execute(stale)==1);assert(mn_close(&id)==1&&id==0);return 0;}
