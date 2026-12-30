from pathlib import Path
import os,sys,tempfile,subprocess,shutil,resource,json,hashlib
r=Path(__file__).resolve().parent;report=Path(sys.argv[1]);report.mkdir(parents=True,exist_ok=False)
port=int(os.environ['MYSQL_TEST_PORT']);assert 0<port<65536
repo=r.parents[2]
source=subprocess.check_output(['git','rev-parse','HEAD','HEAD^{tree}'],cwd=repo,text=True).splitlines()
names=subprocess.check_output(['git','ls-files','-z'],cwd=repo).decode().split('\0')
inventory={n:hashlib.sha256((repo/n).read_bytes()).hexdigest() for n in names if n}
subprocess.run(['git','diff','--quiet','HEAD'],cwd=repo,check=True)
manifest=json.loads((r/'inputs.json').read_text())
for path,digest in manifest.items():
 if hashlib.sha256((r/path).read_bytes()).hexdigest()!=digest:raise RuntimeError('changed private driver source '+path)

w=Path(tempfile.mkdtemp(prefix='mysql-blob-',dir=os.environ.get('TMPDIR','/tmp')));[shutil.copy2(r/f,w/f) for f in ['main.rs','blob_boundary.rt','blob_driver.rs']];shutil.copy2(r.parent/'native/boundary.rt',w/'boundary.rt');h=Path(os.environ['RATTLE_HOME']);root=h/'toolchain/root';stem=str(w/'consumer');name='mysql_raw_blob'
def run(a):
 q=subprocess.run([str(h/'bin/rattle')]+a,cwd=root,capture_output=True,text=True,timeout=90);print(a[0],q.returncode,q.stderr[-2500:],flush=True);assert q.returncode==0
args=(h/'toolchain/steps/bodies.args').read_text().splitlines();args=[x.replace('@NAME@',name).replace('@OUT@',stem).replace('@ROOT@',str(w/'main.rs')) for x in args if x!='@EXTRA@'];run(args);run(['export',stem+'.rtb','--crate-name',name,'--output',stem+'.exports']);run(['object',stem+'.rtb']+[str(p) for p in root.glob('bazel-out/k8-fastbuild/bin/library/*/*.rtg')]+['--crate-name',name,'--output',stem+'.o']);run(['imports',stem+'.o','--crate-name',name,'--output',stem+'.imports.o']);print(subprocess.check_output(['nm','-u',stem+'.imports.o'],text=True))
headers=Path(os.environ.get('MYSQL_PREFIX','/usr'));client=r.parent/'c/client.c'
q=subprocess.run(['cc','-std=c11','-Wall','-Wextra','-Werror','-pthread','-I'+str(headers/'include/mariadb'),str(r/'blob_shim.c'),str(client),stem+'.imports.o','-Wl,--no-as-needed','-L'+str(headers/'lib/x86_64-linux-gnu'),'-lmariadb','-o',stem+'.image'],capture_output=True,text=True);print('CC',q.returncode,q.stderr,flush=True)
assert q.returncode==0
a=(h/'toolchain/steps/theorem.args').read_text().splitlines();a=[x.replace('@NAME@',name).replace('@OUT@',stem).replace('@ROOT@',str(w/'main.rs')) for x in a if x!='@EXTRA@'];a+=['--antt','Lib.antt='+str(r/'proofs/Lib.antt')]
for i,x in enumerate(a[:-1]):
 if x=='--threads':a[i+1]='1'
def cap():resource.setrlimit(resource.RLIMIT_AS,(8*1024**3,8*1024**3))
q=subprocess.run([str(h/'bin/rattle')]+a,cwd=root,capture_output=True,text=True,timeout=60,preexec_fn=cap);print('BOUNDED_THEOREM',q.returncode,q.stdout[-1000:],q.stderr[-3500:],flush=True)
assert q.returncode==0
if q.returncode==0:
 ta=['typing',stem+'.theorem','--crate-name',name,'--output',stem+'.typing']
 for i,x in enumerate(a[:-1]):
  if x in ('--logic-hashes','--logic','--contracts'):ta += [x,a[i+1]]
 run(ta)
 va=(h/'toolchain/steps/verdict.args').read_text().splitlines();va=[x.replace('@NAME@',name).replace('@OUT@',stem).replace('@ROOT@',str(w/'main.rs')) for x in va if x!='@EXTRA@'];va+=['--image',stem+'.image']
 for n in ['mn_open','mn_close','mn_prepare','mn_execute','mn_control','mn_insert_metadata','mn_bind','mn_scalar']:va+=['--axiom',name+'::boundary::'+n]
 for n in ['mn_bind_blob','mn_blob']:va+=['--axiom',name+'::blob_boundary::'+n]
 run(va);print('ACTUAL_PREMISES',Path(stem+'.verdict.axioms').read_text());shutil.copy2(stem+'.verdict',report/'consumer.verdict');shutil.copy2(stem+'.verdict.axioms',report/'consumer.verdict.axioms')

actual=sorted(line.split()[1].rstrip(",") for line in (report/"consumer.verdict.axioms").read_text().splitlines() if line.startswith("axiom "))
assert actual==['mysql_raw_blob::blob_boundary::mn_bind_blob', 'mysql_raw_blob::blob_boundary::mn_blob', 'mysql_raw_blob::boundary::mn_bind', 'mysql_raw_blob::boundary::mn_close', 'mysql_raw_blob::boundary::mn_control', 'mysql_raw_blob::boundary::mn_execute', 'mysql_raw_blob::boundary::mn_insert_metadata', 'mysql_raw_blob::boundary::mn_open', 'mysql_raw_blob::boundary::mn_prepare', 'mysql_raw_blob::boundary::mn_scalar']

for mode in ['create','verify']:
 subprocess.run([str(report/'consumer.verdict'),str(port),mode],check=True,timeout=30)
assert source==subprocess.check_output(['git','rev-parse','HEAD','HEAD^{tree}'],cwd=repo,text=True).splitlines()
assert inventory=={n:hashlib.sha256((repo/n).read_bytes()).hexdigest() for n in inventory}
(report/'native-evidence.json').write_text(json.dumps({'status':'passed','source':source,'inventory':inventory,'premises':actual,'checks':['theorem','typing','conditional_verdict','native_engine_create','native_engine_verify','oversized_result_rejected','duplicate_rows_rejected']},sort_keys=True)+'\n')
