#include <mysql.h>
#include <stdlib.h>
#include <string.h>
/* All Connector/C structs remain in C; Rust sees only owned opaque handles. */
typedef struct { MYSQL *db; } Conn;
typedef struct { MYSQL_STMT *stmt; MYSQL_BIND *params; unsigned long *lens; my_bool *nulls; unsigned int count; } Stmt;
void *pm_open(unsigned int port) {
 Conn *c=calloc(1,sizeof(*c)); if(!c)return NULL;
 c->db=mysql_init(NULL); if(!c->db){free(c);return NULL;}
 my_bool reconnect=0; if(mysql_options(c->db,MYSQL_OPT_RECONNECT,&reconnect)){mysql_close(c->db);free(c);return NULL;}
 unsigned int timeout=5; mysql_options(c->db,MYSQL_OPT_CONNECT_TIMEOUT,&timeout);
 if(!mysql_real_connect(c->db,"127.0.0.1","root","","public",port,NULL,0)){mysql_close(c->db);free(c);return NULL;}
 if(mysql_options(c->db,MYSQL_OPT_RECONNECT,&reconnect)){mysql_close(c->db);free(c);return NULL;}
 if(mysql_set_character_set(c->db,"utf8mb4")){mysql_close(c->db);free(c);return NULL;}
 return c;
}
void pm_close(void *p){Conn *c=p;if(c){mysql_close(c->db);free(c);}}
void pm_finalize(void *p){Stmt *s=p;if(s){mysql_stmt_close(s->stmt);free(s->params);free(s->lens);free(s->nulls);free(s);}}
void *pm_prepare(void *p,const unsigned char *sql,unsigned long len){
 Conn *c=p; Stmt *s=calloc(1,sizeof(*s));if(!s)return NULL;
 s->stmt=mysql_stmt_init(c->db);if(!s->stmt){free(s);return NULL;}
 if(mysql_stmt_prepare(s->stmt,(const char*)sql,len)){pm_finalize(s);return NULL;}
 s->count=mysql_stmt_param_count(s->stmt);
 if(s->count){s->params=calloc(s->count,sizeof(MYSQL_BIND));s->lens=calloc(s->count,sizeof(unsigned long));s->nulls=calloc(s->count,sizeof(my_bool));if(!s->params||!s->lens||!s->nulls){pm_finalize(s);return NULL;}}
 return s;
}
unsigned int pm_params(void *p){return ((Stmt*)p)->count;}
int pm_bind(void *p,unsigned int i,const unsigned char *v,unsigned long n,int null){
 Stmt*s=p;if(i>=s->count)return 1;s->lens[i]=n;s->nulls[i]=null!=0;
 s->params[i].buffer_type=MYSQL_TYPE_STRING;s->params[i].buffer=(void*)v;s->params[i].buffer_length=n;s->params[i].length=&s->lens[i];s->params[i].is_null=&s->nulls[i];return 0;
}
int pm_execute(void*p){Stmt*s=p;if(s->count&&mysql_stmt_bind_param(s->stmt,s->params))return 1;return mysql_stmt_execute(s->stmt);}
unsigned long long pm_insert_id(void*p){return mysql_stmt_insert_id(((Stmt*)p)->stmt);}
unsigned long long pm_affected_rows(void*p){return mysql_stmt_affected_rows(((Stmt*)p)->stmt);}
/* Bounded scalar text result. Failures after execution require caller rollback. */
int pm_scalar(void*p,unsigned char*out,unsigned long cap,unsigned long*len,int*null){
 Stmt*s=p;MYSQL_BIND b;my_bool isnull=0,error=0;memset(&b,0,sizeof(b));
 if(mysql_stmt_field_count(s->stmt)!=1)return 1;
 b.buffer_type=MYSQL_TYPE_STRING;b.buffer=out;b.buffer_length=cap;b.length=len;b.is_null=&isnull;b.error=&error;
 if(mysql_stmt_bind_result(s->stmt,&b))return 1;
 int rc=mysql_stmt_fetch(s->stmt);if(rc!=0||error||*len>cap)return 1;*null=isnull;
 if(mysql_stmt_fetch(s->stmt)!=MYSQL_NO_DATA)return 1;
 return 0;
}
int pm_control(void*p,int action){Conn*c=p;const char*sql=action==0?"START TRANSACTION":action==1?"COMMIT":"ROLLBACK";return mysql_real_query(c->db,sql,(unsigned long)strlen(sql));}
/* Result bindings live in a separately owned object until all rows are copied. */
typedef struct { Stmt *s; unsigned int count; MYSQL_BIND *bind; unsigned long *length; my_bool *nulls; my_bool *errors; } Rows;
void pm_rows_close(void*p){Rows*r=p;if(r){free(r->bind);free(r->length);free(r->nulls);free(r->errors);free(r);}}
void*pm_rows_open(void*p){Stmt*s=p;unsigned int n=mysql_stmt_field_count(s->stmt);if(!n||n>64)return NULL;Rows*r=calloc(1,sizeof(*r));if(!r)return NULL;r->s=s;r->count=n;r->bind=calloc(n,sizeof(MYSQL_BIND));r->length=calloc(n,sizeof(unsigned long));r->nulls=calloc(n,sizeof(my_bool));r->errors=calloc(n,sizeof(my_bool));if(!r->bind||!r->length||!r->nulls||!r->errors){pm_rows_close(r);return NULL;}for(unsigned int i=0;i<n;i++){r->bind[i].buffer_type=MYSQL_TYPE_STRING;r->bind[i].length=&r->length[i];r->bind[i].is_null=&r->nulls[i];r->bind[i].error=&r->errors[i];}if(mysql_stmt_bind_result(s->stmt,r->bind)){pm_rows_close(r);return NULL;}return r;}
unsigned int pm_columns(void*p){return ((Rows*)p)->count;}
int pm_next(void*p){Rows*r=p;int status=mysql_stmt_fetch(r->s->stmt);if(status==MYSQL_NO_DATA)return 0;return status==0||status==MYSQL_DATA_TRUNCATED?1:-1;}
unsigned long pm_length(void*p,unsigned int i){Rows*r=p;return i<r->count?r->length[i]:0;}
int pm_null(void*p,unsigned int i){Rows*r=p;return i<r->count?r->nulls[i]:1;}
int pm_copy_column(void*p,unsigned int i,unsigned char*out,unsigned long length){Rows*r=p;if(i>=r->count||length!=r->length[i])return 1;MYSQL_BIND b;memset(&b,0,sizeof(b));my_bool error=0;b.buffer_type=MYSQL_TYPE_STRING;b.buffer=out;b.buffer_length=length;b.error=&error;return mysql_stmt_fetch_column(r->s->stmt,&b,i,0)||error;}
/* Explicit raw BLOB path. Legacy text bindings/results above are unchanged. */
int pm_bind_blob(void*p,unsigned int i,const unsigned char*v,unsigned long n,int null){
 Stmt*s=p;if(i>=s->count||n>4095)return 1;s->lens[i]=n;s->nulls[i]=null!=0;
 s->params[i].buffer_type=MYSQL_TYPE_BLOB;s->params[i].buffer=(void*)v;s->params[i].buffer_length=n;s->params[i].length=&s->lens[i];s->params[i].is_null=&s->nulls[i];return 0;
}
int pm_blob_scalar(void*p,unsigned char*out,unsigned long cap,unsigned long*len,int*null){
 Stmt*s=p;if(mysql_stmt_field_count(s->stmt)!=1||cap>4095)return 1;
 MYSQL_RES*meta=mysql_stmt_result_metadata(s->stmt);if(!meta)return 1;
 MYSQL_FIELD*f=mysql_fetch_fields(meta);int binary=f&&f[0].charsetnr==63&&(f[0].type==MYSQL_TYPE_TINY_BLOB||f[0].type==MYSQL_TYPE_MEDIUM_BLOB||f[0].type==MYSQL_TYPE_LONG_BLOB||f[0].type==MYSQL_TYPE_BLOB);mysql_free_result(meta);if(!binary)return 1;
 MYSQL_BIND b;my_bool isnull=0,error=0;memset(&b,0,sizeof(b));*len=0;*null=0;
 b.buffer_type=MYSQL_TYPE_BLOB;b.buffer=out;b.buffer_length=cap;b.length=len;b.is_null=&isnull;b.error=&error;
 if(mysql_stmt_bind_result(s->stmt,&b))return 1;
 int rc=mysql_stmt_fetch(s->stmt);if(rc!=0||error||*len>cap||*len>4095)return 1;*null=isnull;
 if(mysql_stmt_fetch(s->stmt)!=MYSQL_NO_DATA){return 1;}
 return 0;
}

/* Typed-only DO 0 refreshes normal OK status; ping leaves cached flags.
 * No tables/functions/reconnect. 1 active, 0 inactive, 2 error. */
int pm_tx_active(void*p){Conn*c=p;if(!c||!c->db)return 2;
 if(mysql_real_query(c->db,"DO 0",4)||mysql_field_count(c->db)!=0)return 2;
 return(c->db->server_status&SERVER_STATUS_IN_TRANS)?1:0;}

/* 0: same active TX acknowledged; 1: inactive before command; 2: ambiguity/error. */
#include <stdio.h>
int pm_savepoint(void*p,unsigned int action,unsigned long long mark){
 Conn*c=p;if(!c||!c->db||action>2||mark==0)return 2;
 int active=pm_tx_active(p);if(active==0)return 1;if(active!=1)return 2;
 const char*verb=action==0?"SAVEPOINT":action==1?"ROLLBACK TO SAVEPOINT":"RELEASE SAVEPOINT";
 char sql[96];int n=snprintf(sql,sizeof(sql),"%s pack_sp_%llu",verb,mark);
 if(n<0||(size_t)n>=sizeof(sql)||mysql_real_query(c->db,sql,(unsigned long)n)||mysql_field_count(c->db)!=0)return 2;
 return pm_tx_active(p)==1?0:2;
}

/* Combined prepared execution/count. Only the adapter's structural plain INSERT
 * admission supplies SQL meaning; this boundary bounds observed metadata. */
int pm_execute_count(void*p,unsigned long long*out){*out=0;Stmt*s=p;
 if(!s||!s->stmt||mysql_stmt_field_count(s->stmt)!=0)return 1;
 if(pm_execute(p)||mysql_stmt_field_count(s->stmt)!=0)return 1;
 unsigned long long n=pm_affected_rows(p);if(n>16)return 1;*out=n;return 0;
}
