/* Control-flow stub only; real MySQL state transitions are a separate CI check. */
#include <assert.h>
#include "../c/client.c"
static int fail_query,fields;static unsigned int refreshed,calls;
int STDCALL mysql_real_query(MYSQL*m,const char*q,unsigned long n){assert(n==4&&!memcmp(q,"DO 0",4));calls++;if(fail_query)return 1;m->server_status=refreshed;return 0;}
unsigned int STDCALL mysql_field_count(MYSQL*m){(void)m;return (unsigned int)fields;}
int main(void){MYSQL db;memset(&db,0,sizeof db);Conn c={&db};db.server_status=SERVER_STATUS_IN_TRANS;refreshed=0;assert(pm_tx_active(&c)==0);refreshed=SERVER_STATUS_IN_TRANS|SERVER_STATUS_AUTOCOMMIT;assert(pm_tx_active(&c)==1);fail_query=1;assert(pm_tx_active(&c)==2);fail_query=0;fields=1;assert(pm_tx_active(&c)==2);assert(pm_tx_active(NULL)==2);assert(calls==4);return 0;}
