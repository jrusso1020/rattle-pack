/* Runtime acceptance only: trusted Connector/C and real MySQL, not a proof. */
#include "client.c"
#include <assert.h>
#include <stdio.h>
static void sql(Conn*c,const char*s){assert(mysql_real_query(c->db,s,(unsigned long)strlen(s))==0);}
int main(int argc,char**argv){assert(argc==2);unsigned port=(unsigned)strtoul(argv[1],NULL,10);Conn*c=pm_open(port);Conn*k=pm_open(port);assert(c&&k);
 assert(pm_savepoint(c,0,1)==1);
 sql(c,"CREATE TABLE IF NOT EXISTS public.native_savepoint_probe(id BIGINT PRIMARY KEY) ENGINE=InnoDB");sql(c,"DELETE FROM public.native_savepoint_probe");
 assert(pm_control(c,0)==0);assert(pm_savepoint(c,0,1)==0);
 sql(c,"INSERT INTO public.native_savepoint_probe VALUES(1)");
 const char*duplicate="INSERT INTO public.native_savepoint_probe VALUES(1)";
 assert(mysql_real_query(c->db,duplicate,(unsigned long)strlen(duplicate))!=0);assert(mysql_errno(c->db)==1062);
 assert(pm_savepoint(c,1,1)==0);assert(pm_savepoint(c,2,1)==0);assert(pm_tx_active(c)==1);
 sql(c,"INSERT INTO public.native_savepoint_probe VALUES(2)");assert(pm_control(c,2)==0);
 assert(pm_savepoint(c,1,1)==1);assert(pm_control(c,0)==0);assert(pm_savepoint(c,1,1)==2);assert(pm_control(c,2)==0);
 assert(pm_control(c,0)==0);assert(pm_savepoint(c,0,2)==0);
 char kill[80];snprintf(kill,sizeof(kill),"KILL CONNECTION %lu",mysql_thread_id(c->db));sql(k,kill);
 assert(pm_savepoint(c,1,2)==2);assert(pm_savepoint(c,0,3)==2);
 pm_close(c);sql(k,"DROP TABLE public.native_savepoint_probe");pm_close(k);puts("PASS real inactive/duplicate recovery/lost mark/KILL no reconnect");return 0;}
