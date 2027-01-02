/* Production helper compiled verbatim; only Connector/C I/O is stubbed. */
#define mysql_stmt_field_count test_field_count
#define mysql_stmt_execute test_execute
#define mysql_stmt_affected_rows test_affected_rows
#include "client.c"
#include <assert.h>
#include <limits.h>
static unsigned fields;static int failed,calls,reads;static unsigned long long affected;
unsigned int test_field_count(MYSQL_STMT*p){(void)p;return fields;}
int test_execute(MYSQL_STMT*p){(void)p;calls++;return failed;}
unsigned long long test_affected_rows(MYSQL_STMT*p){(void)p;reads++;return affected;}
int main(void){Stmt s={0};s.stmt=(MYSQL_STMT*)1;unsigned long long out=0;fields=0;failed=0;affected=5;
 assert(pm_execute_count(&s,&out)==0&&out==5&&calls==1&&reads==1);
 fields=1;calls=reads=0;out=9;assert(pm_execute_count(&s,&out)==1&&out==0&&calls==0&&reads==0);
 fields=0;failed=1;assert(pm_execute_count(&s,&out)==1&&out==0&&reads==0);
 failed=0;affected=ULLONG_MAX;assert(pm_execute_count(&s,&out)==1&&out==0);
 affected=17;assert(pm_execute_count(&s,&out)==1&&out==0);
 affected=16;assert(pm_execute_count(&s,&out)==0&&out==16);
 assert(pm_execute_count(NULL,&out)==1&&out==0);s.stmt=NULL;assert(pm_execute_count(&s,&out)==1&&out==0);return 0;}
