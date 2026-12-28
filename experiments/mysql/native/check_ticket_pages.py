"""Runtime-only native fixture; requires fresh disposable public MySQL database."""
import pathlib,tempfile,shutil,subprocess,os
repo=pathlib.Path(__file__).resolve().parents[3];shared=pathlib.Path(os.environ.get('SHARED_SOURCE',repo));w=pathlib.Path(tempfile.mkdtemp(prefix='native-pages-'));src=w/'source';src.mkdir()
for p in (repo/'experiments/mysql/native').iterdir():
 if p.suffix in ('.rs','.rt'):shutil.copy2(p,src/p.name)
shutil.copy2(shared/'examples/portable-db/src/ticket_pages.rs',src/'ticket_pages.rs')
(src/'main.rs').write_text('mod boundary;mod driver;mod adapter;mod plan;mod error;mod ticket_pages;\nuse boundary::Connection;use error::Error;\nfn main()->u8 {let port:u16=std::env::args().nth(1).unwrap().parse().unwrap();let mut c=Connection::open(port.into()).unwrap();c.execute("CREATE TABLE portable_tickets(id BIGINT PRIMARY KEY,queue BIGINT NOT NULL,priority BIGINT NOT NULL) ENGINE=InnoDB",&[]).unwrap();ticket_pages::check(&adapter::Mysql::open(port).unwrap()).unwrap();0}\n')
stage=w/'native_pages';subprocess.run([str(shared/'scripts/stage'),str(stage),str(src/'main.rs'),'db'],check=True)
h=pathlib.Path(os.environ['RATTLE_HOME']);root=h/'toolchain/root';stem=str(w/'consumer');name='native_pages'
a=(h/'toolchain/steps/bodies.args').read_text().splitlines();a=[s.replace('@NAME@',name).replace('@OUT@',stem).replace('@ROOT@',str(stage/'src/main.rs')) for s in a if s!='@EXTRA@']
def run(args):subprocess.run([str(h/'bin/rattle')]+args,cwd=root,check=True)
run(a);run(['export',stem+'.rtb','--crate-name',name,'--output',stem+'.exports']);run(['object',stem+'.rtb']+[str(p) for p in root.glob('bazel-out/k8-fastbuild/bin/library/*/*.rtg')]+['--crate-name',name,'--output',stem+'.o']);run(['imports',stem+'.o','--crate-name',name,'--output',stem+'.imports.o'])
subprocess.run(['gcc','-pthread',str(repo/'experiments/mysql/native/shim.c'),str(repo/'experiments/mysql/c/client.c'),'-I'+os.environ['MYSQL_INCLUDE_DIR'],stem+'.imports.o','-L'+os.environ['MYSQL_LIB_DIR'],'-l:libmariadb.so.3','-o',stem+'.image'],check=True)
run(['link',stem+'.o']+[str(root/f'bazel-out/k8-fastbuild/bin/library/{n}/{n}.rto') for n in ['core','os','access','heap','global','alloc','std','arena','bump']]+['--unproved','--crate-name',name,'--output',stem+'.bin','--image',stem+'.image'])
print('BINARY',stem+'.bin')

subprocess.run([stem+'.bin',os.environ['MYSQL_TEST_PORT']],check=True)
print('PASS native bound queue/two keyset pages [1,2],[3,4]; UNPROVED diagnostic only')
