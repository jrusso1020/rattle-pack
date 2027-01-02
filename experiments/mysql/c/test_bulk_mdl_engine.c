/* Real-engine acceptance, not a proof of Connector/C or SQL semantics. */
#include "client.c"
#include <assert.h>
#include <stdio.h>
static void command(Conn*c,const char*s){assert(mysql_real_query(c->db,s,(unsigned long)strlen(s))==0);}
static char*definition(Conn*c){command(c,"SHOW CREATE TABLE public.portable_bulk_rows");MYSQL_RES*r=mysql_store_result(c->db);assert(r);MYSQL_ROW row=mysql_fetch_row(r);assert(row&&row[1]);size_t n=strlen(row[1])+1;char*out=malloc(n);assert(out);memcpy(out,row[1],n);mysql_free_result(r);return out;}
int main(int argc,char**argv){assert(argc==2);unsigned port=(unsigned)strtoul(argv[1],NULL,10);Conn*owner=pm_open(port);Conn*peer=pm_open(port);assert(owner&&peer);
 char*before=definition(peer);command(peer,"SET SESSION lock_wait_timeout=1");
 assert(pm_control(owner,0)==0);assert(pm_tx_active(owner)==1);
 const char*lock="SELECT `id` FROM `public`.`portable_bulk_rows` WHERE 1 = 0";
 void*statement=pm_prepare(owner,(const unsigned char*)lock,(unsigned long)strlen(lock));assert(statement);assert(pm_execute(statement)==0);void*rows=pm_rows_open(statement);assert(rows&&pm_columns(rows)==1&&pm_next(rows)==0);pm_rows_close(rows);pm_finalize(statement);assert(pm_tx_active(owner)==1);
 const char*alter="ALTER TABLE public.portable_bulk_rows COMMENT='mdl-probe'";
 assert(mysql_real_query(peer->db,alter,(unsigned long)strlen(alter))!=0);assert(mysql_errno(peer->db)==1205);assert(pm_tx_active(owner)==1);
 assert(pm_control(owner,2)==0);assert(pm_tx_active(owner)==0);
 command(peer,alter);command(peer,"ALTER TABLE public.portable_bulk_rows COMMENT=''");
 char*after=definition(peer);assert(strcmp(before,after)==0);free(before);free(after);pm_close(owner);pm_close(peer);puts("PASS table MDL blocks ALTER until rollback; comment restored");return 0;}
