#include "../native/shim.c"

extern int pm_bind_blob(void*,unsigned int,const unsigned char*,unsigned long,int);
extern int pm_blob_scalar(void*,unsigned char*,unsigned long,unsigned long*,int*);
uint32_t mn_bind_blob(uint64_t id,uint32_t index,const unsigned char*v,size_t n,uint32_t null){pthread_mutex_lock(&lock);int i=find(id);uint32_t r=1;if(i>=0&&slots[i].statement&&index<16&&n<=4095&&null<=1){if(n)memcpy(slots[i].binds[index],v,n);r=pm_bind_blob(slots[i].statement,index,slots[i].binds[index],n,null)?1:0;}pthread_mutex_unlock(&lock);return r;}
uint32_t mn_blob(uint64_t id,unsigned char*out,size_t cap,size_t*copied){*copied=0;pthread_mutex_lock(&lock);int i=find(id);uint32_t r=1;unsigned long n=0;int null=0;if(i>=0&&slots[i].statement&&cap<=4095&&!pm_blob_scalar(slots[i].statement,out,cap,&n,&null)&&n<=cap){*copied=n;r=null?4:0;}pthread_mutex_unlock(&lock);return r;}
