/* Exact helper control-flow unit; not an engine test. */
#include <assert.h>
#include <stddef.h>
#include <limits.h>
typedef struct {void*stmt;}Stmt;
static unsigned fields;static int failed,calls,reads;static unsigned long long affected;
unsigned int mysql_stmt_field_count(void*p){(void)p;return fields;}
int pm_execute(void*p){(void)p;calls++;return failed;}
unsigned long long pm_affected_rows(void*p){(void)p;reads++;return affected;}
int pm_execute_count(void*p,unsigned long long*out){*out=0;Stmt*s=p;
 if(!s||!s->stmt||mysql_stmt_field_count(s->stmt)!=0)return 1;
 if(pm_execute(p)||mysql_stmt_field_count(s->stmt)!=0)return 1;
 unsigned long long n=pm_affected_rows(p);if(n>16)return 1;*out=n;return 0;
}

int main(void){Stmt s={(void*)1};unsigned long long out=0;fields=0;failed=0;affected=5;
 assert(pm_execute_count(&s,&out)==0&&out==5&&calls==1&&reads==1);
 fields=1;calls=reads=0;out=9;assert(pm_execute_count(&s,&out)==1&&out==0&&calls==0&&reads==0);
 fields=0;failed=1;assert(pm_execute_count(&s,&out)==1&&out==0&&reads==0);
 failed=0;affected=ULLONG_MAX;assert(pm_execute_count(&s,&out)==1&&out==0);
 affected=17;assert(pm_execute_count(&s,&out)==1&&out==0);
 affected=16;assert(pm_execute_count(&s,&out)==0&&out==16);
 assert(pm_execute_count(NULL,&out)==1&&out==0);s.stmt=NULL;assert(pm_execute_count(&s,&out)==1&&out==0);return 0;}
