#include <assert.h>
#include <stdio.h>
#include <string.h>
typedef struct{void*db;}Conn;
static int pre,post,states,query_error,queries;static char command[96];
int pm_tx_active(void*p){(void)p;return states++?post:pre;}
int mysql_real_query(void*p,const char*sql,unsigned long n){(void)p;queries++;memcpy(command,sql,n);command[n]=0;return query_error;}
unsigned int mysql_field_count(void*p){(void)p;return 0;}
int pm_savepoint(void*p,unsigned int action,unsigned long long mark){
 Conn*c=p;if(!c||!c->db||action>2||mark==0)return 2;
 int active=pm_tx_active(p);if(active==0)return 1;if(active!=1)return 2;
 const char*verb=action==0?"SAVEPOINT":action==1?"ROLLBACK TO SAVEPOINT":"RELEASE SAVEPOINT";
 char sql[96];int n=snprintf(sql,sizeof(sql),"%s pack_sp_%llu",verb,mark);
 if(n<0||(size_t)n>=sizeof(sql)||mysql_real_query(c->db,sql,(unsigned long)n)||mysql_field_count(c->db)!=0)return 2;
 return pm_tx_active(p)==1?0:2;
}

int main(void){Conn c={(void*)1};for(unsigned a=0;a<3;a++){pre=post=1;states=queries=query_error=0;assert(pm_savepoint(&c,a,18446744073709551615ULL)==0);assert(queries==1);assert(strstr(command,"pack_sp_18446744073709551615"));}
pre=0;states=queries=0;assert(pm_savepoint(&c,0,1)==1&&queries==0);
pre=2;states=queries=0;assert(pm_savepoint(&c,1,1)==2&&queries==0);
pre=1;post=0;states=queries=0;assert(pm_savepoint(&c,1,1)==2&&queries==1);
pre=post=1;query_error=1;states=queries=0;assert(pm_savepoint(&c,2,1)==2&&queries==1);
assert(pm_savepoint(&c,3,1)==2);assert(pm_savepoint(&c,0,0)==2);return 0;}
