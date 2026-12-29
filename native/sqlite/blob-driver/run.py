from pathlib import Path
import subprocess,shutil,tempfile,sys,resource
import os
if len(sys.argv)!=2 or sys.argv[1] not in ('--runtime-only','--proof-unit','--full-proof'):raise SystemExit('choose --full-proof, --proof-unit or --runtime-only explicitly')
h=Path(os.environ['RATTLE_HOME']);root=h/'toolchain/root';src=Path(__file__).parent;assert (h/'UPSTREAM_COMMIT').read_text().strip()=='3237c1496bb7566637d2bacf51c67d8c984d4e56';w=Path(tempfile.mkdtemp(dir='/dev/shm',prefix='p9a-'));stem=str(w/'consumer');name='sqlite_blob_driver'
import json,hashlib
report=Path(os.environ['SQLITE_BLOB_DRIVER_REPORT']) if os.environ.get('SQLITE_BLOB_DRIVER_REPORT') else None
source=None
if report is not None:
 if sys.argv[1]!='--full-proof':raise RuntimeError('receipt requires full proof mode')
 if report.exists() and any(report.iterdir()):raise RuntimeError('fresh report directory required')
 report.mkdir(parents=True,exist_ok=True)
 repo=src.parents[2]
 source=subprocess.check_output(['git','rev-parse','HEAD','HEAD^{tree}'],cwd=repo,text=True).splitlines()
 subprocess.run(['git','diff','--quiet','HEAD','--','native/sqlite/blob-driver','native/sqlite/adapter/boundary.rt','native/sqlite/adapter/shim.c'],cwd=repo,check=True)
manifest=json.loads((src/'inputs.json').read_text())
expected={'main.rs','blob_driver.rs','blob_boundary.rt','blob_shim.c','proofs/Lib.antt','../adapter/boundary.rt','../adapter/shim.c','run.py'}
if set(manifest)!=expected:raise RuntimeError('private driver source scope mismatch')
if report is not None:(report/'source-inputs.json').write_text(json.dumps({'source':source,'inputs':manifest},sort_keys=True))
for filename,digest in manifest.items():
 if hashlib.sha256((src/filename).read_bytes()).hexdigest()!=digest:raise RuntimeError('private driver source digest mismatch: '+filename)
for f in ['blob_boundary.rt','blob_driver.rs','main.rs']:shutil.copy2(src/f,w/f)
shutil.copy2(src.parent/'adapter/boundary.rt',w/'boundary.rt')
def run(args):
 p=subprocess.run([str(h/'bin/rattle')]+args,cwd=root,capture_output=True,text=True,timeout=90);print(args[0],p.returncode,p.stderr[-2500:],flush=True);assert p.returncode==0
args=(h/'toolchain/steps/bodies.args').read_text().splitlines();args=[x.replace('@NAME@',name).replace('@OUT@',stem).replace('@ROOT@',str(w/'main.rs')) for x in args if x!='@EXTRA@'];run(args)
run(['export',stem+'.rtb','--crate-name',name,'--output',stem+'.exports']);run(['object',stem+'.rtb']+[str(p) for p in root.glob('bazel-out/k8-fastbuild/bin/library/*/*.rtg')]+['--crate-name',name,'--output',stem+'.o']);run(['imports',stem+'.o','--crate-name',name,'--output',stem+'.imports.o']);p=subprocess.run(['nm','-u',stem+'.imports.o'],capture_output=True,text=True);print('FOREIGN_IMPORTS',p.stdout,flush=True);assert 'ps_bind_blob' in p.stdout and 'ps_copy_blob' in p.stdout
subprocess.run(['cc','-std=c11','-Wall','-Wextra','-Werror','-pthread',str(src/'blob_shim.c'),stem+'.imports.o','-Wl,--no-as-needed','-l:libsqlite3.so.0','-o',stem+'.image'],check=True)
run(['link',stem+'.o']+[str(root/f'bazel-out/k8-fastbuild/bin/library/{n}/{n}.rto') for n in ['core','os','access','heap','global','alloc','std','arena','bump']]+['--unproved','--crate-name',name,'--output',stem+'.bin','--image',stem+'.image']);subprocess.run([stem+'.bin',str(w/'blob.db')],check=True,timeout=30);print('PASS private raw driver SQLite runtime; NOT public model support',flush=True)
if '--proof-unit' in sys.argv or '--full-proof' in sys.argv:
 args=(h/'toolchain/steps/theorem.args').read_text().splitlines();args=[x.replace('@NAME@',name).replace('@OUT@',stem).replace('@ROOT@',str(w/'main.rs')) for x in args if x!='@EXTRA@'];args+=['--antt','Lib.antt='+str(src/'proofs/Lib.antt')]
 if '--full-proof' not in sys.argv:args+=['--only','blob_driver']
 for i,a in enumerate(args[:-1]):
  if a=='--threads':args[i+1]='1'
 def limit():resource.setrlimit(resource.RLIMIT_AS,(8*1024**3,8*1024**3))
 try:
  p=subprocess.run([str(h/'bin/rattle')]+args,cwd=root,capture_output=True,text=True,timeout=60,preexec_fn=limit);print('FULL_HARNESS_THEOREM' if '--full-proof' in sys.argv else 'NARROW_DRIVER_THEOREM',p.returncode,p.stdout[-1000:]+p.stderr[-5000:],flush=True);assert p.returncode==0
  ta=['typing',stem+'.theorem','--crate-name',name,'--output',stem+'.typing']
  for i,a in enumerate(args[:-1]):
   if a in ('--logic-hashes','--logic','--contracts'):ta += [a,args[i+1]]
  run(ta)
  if '--full-proof' in sys.argv:
   va=(h/'toolchain/steps/verdict.args').read_text().splitlines();va=[x.replace('@NAME@',name).replace('@OUT@',stem).replace('@ROOT@',str(w/'main.rs')) for x in va if x!='@EXTRA@'];va+=['--image',stem+'.image']
   old=['ps_open','ps_close','ps_prepare','ps_bind','ps_step','ps_copy','ps_finalize','ps_shape']
   expected=[name+'::boundary::'+op for op in old]+[name+'::blob_boundary::'+op for op in ['ps_bind_blob','ps_copy_blob']]
   for op in expected:va+=['--axiom',op]
   run(va)
   text=Path(stem+'.verdict.axioms').read_text();actual=sorted(line.split()[1].rstrip(',') for line in text.splitlines() if line.startswith('axiom '));assert actual==sorted(expected),(actual,expected);print('EXACT_TEN_USED_PREMISES',text,flush=True)
   subprocess.run([stem+'.verdict',str(w/'verified.db')],check=True,timeout=30);print('PASS full private harness conditional verdict runtime',flush=True)
   if report is not None:
    for filename,digest in manifest.items():
     if hashlib.sha256((src/filename).read_bytes()).hexdigest()!=digest:raise RuntimeError('source changed during proof')
    if subprocess.check_output(['git','rev-parse','HEAD','HEAD^{tree}'],cwd=repo,text=True).splitlines()!=source:raise RuntimeError('source revision changed')
    for suffix in ('.theorem','.typing','.verdict.axioms'):
     shutil.copy2(stem+suffix,report/('consumer'+suffix))
    receipt={'schema':1,'status':'passed','source':source,'inputs':manifest,'premises':actual,'checks':{'theorem':True,'typing':True,'conditional_verdict':True,'runtime':True},'scope':'private explicit raw SQLite driver; no public model capability'}
    (report/'receipt.json').write_text(json.dumps(receipt,sort_keys=True)+'\n')


 except subprocess.TimeoutExpired:
  print('bounded60s TIMEOUT no proof claim',flush=True);raise SystemExit(1)
