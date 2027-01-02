"""Runtime-only native fixture; requires fresh disposable public MySQL database."""
import pathlib,tempfile,shutil,subprocess,os
repo=pathlib.Path(__file__).resolve().parents[3];shared=pathlib.Path(os.environ.get('SHARED_SOURCE',repo));w=pathlib.Path(tempfile.mkdtemp(prefix='native-pages-'));src=w/'source';src.mkdir()
for p in (repo/'experiments/mysql/native').iterdir():
 if p.suffix in ('.rs','.rt'):shutil.copy2(p,src/p.name)
shutil.copy2(shared/'examples/portable-db/src/ticket_pages.rs',src/'ticket_pages.rs')
shutil.copy2(shared/'examples/portable-db/src/ticket_edits.rs',src/'ticket_edits.rs')
shutil.copy2(shared/'examples/portable-db/src/scalar_values.rs',src/'scalar_values.rs')
shutil.copy2(shared/'examples/portable-db/src/generated_values.rs',src/'generated_values.rs')
shutil.copy2(repo/'experiments/mysql/src/plan.rs',src/'plan.rs')
(src/'main.rs').write_text('mod boundary;mod driver;mod adapter;mod plan;mod error;mod ticket_pages;mod ticket_edits;mod scalar_values;mod generated_values;\nuse boundary::Connection;use error::Error;\nfn main()->u8 {\n let port:u16=std::env::args().nth(1).unwrap().parse().unwrap();\n let db=adapter::Mysql::open(port).unwrap();\n if std::env::args().nth(2).as_deref()==Some("verify") {ticket_edits::verify(&db).unwrap();scalar_values::verify(&db).unwrap();generated_values::verify(&db).unwrap();return 0;}\n let mut c=Connection::open(port.into()).unwrap();\n for sql in ["CREATE TABLE portable_generated(id BIGINT AUTO_INCREMENT PRIMARY KEY,payload BIGINT NOT NULL UNIQUE,stamp BIGINT NOT NULL DEFAULT 19) ENGINE=InnoDB", "CREATE TABLE portable_tickets(id BIGINT PRIMARY KEY,queue BIGINT NOT NULL,priority BIGINT NOT NULL) ENGINE=InnoDB", "CREATE TABLE portable_edits(id BIGINT PRIMARY KEY,payload BIGINT NOT NULL,version BIGINT NOT NULL DEFAULT 1,owner BIGINT NOT NULL DEFAULT 9) ENGINE=InnoDB", "CREATE TABLE portable_history(id BIGINT PRIMARY KEY,ticket BIGINT NOT NULL,version BIGINT NOT NULL,payload BIGINT NOT NULL,UNIQUE(ticket,version),FOREIGN KEY(ticket) REFERENCES portable_edits(id)) ENGINE=InnoDB", "INSERT INTO portable_edits(id,payload,version) VALUES(42,10,9223372036854775807)", "CREATE TABLE portable_scalars(id BIGINT PRIMARY KEY,due DATE DEFAULT \'2000-02-29\',clock_time TIME(6) DEFAULT \'12:34:56.123456\',flag BOOLEAN DEFAULT FALSE,note VARCHAR(64) DEFAULT \'fallback-note\',label VARCHAR(64) NOT NULL DEFAULT \'fallback-label\',version BIGINT NOT NULL DEFAULT 1) ENGINE=InnoDB"] {c.execute(sql,&[]).unwrap();}\n ticket_pages::check(&db).unwrap();ticket_edits::check(&db).unwrap();ticket_edits::race_checks(&db,false).unwrap();scalar_values::check(&db).unwrap();generated_values::check(&db).unwrap();0\n}\n')
stage=w/'native_pages';subprocess.run([str(shared/'scripts/stage'),str(stage),str(src/'main.rs'),'db'],check=True)
h=pathlib.Path(os.environ['RATTLE_HOME']);root=h/'toolchain/root';stem=str(w/'consumer');name='native_pages'
a=(h/'toolchain/steps/bodies.args').read_text().splitlines();a=[s.replace('@NAME@',name).replace('@OUT@',stem).replace('@ROOT@',str(stage/'src/main.rs')) for s in a if s!='@EXTRA@']
def run(args):subprocess.run([str(h/'bin/rattle')]+args,cwd=root,check=True)
run(a);run(['export',stem+'.rtb','--crate-name',name,'--output',stem+'.exports']);run(['object',stem+'.rtb']+[str(p) for p in root.glob('bazel-out/k8-fastbuild/bin/library/*/*.rtg')]+['--crate-name',name,'--output',stem+'.o']);run(['imports',stem+'.o','--crate-name',name,'--output',stem+'.imports.o'])
subprocess.run(['gcc','-pthread',str(repo/'experiments/mysql/native/shim.c'),str(repo/'experiments/mysql/c/client.c'),'-I'+os.environ['MYSQL_INCLUDE_DIR'],stem+'.imports.o','-L'+os.environ['MYSQL_LIB_DIR'],'-l:libmariadb.so.3','-o',stem+'.image'],check=True)
run(['link',stem+'.o']+[str(root/f'bazel-out/k8-fastbuild/bin/library/{n}/{n}.rto') for n in ['core','os','access','heap','global','alloc','std','arena','bump']]+['--unproved','--crate-name',name,'--output',stem+'.bin','--image',stem+'.image'])
print('BINARY',stem+'.bin')

subprocess.run([stem+'.bin',os.environ['MYSQL_TEST_PORT']],check=True)
subprocess.run([stem+'.bin',os.environ['MYSQL_TEST_PORT'],'verify'],check=True)
print('PASS native scalar bool/default/NULL/empty/UTF8/mixed-version/reopen; UNPROVED diagnostic only')
print('PASS native version/history stale/append rollback/overflow/reopen; UNPROVED diagnostic only')
print('PASS native bound queue/two keyset pages [1,2],[3,4]; UNPROVED diagnostic only')
