import pathlib,subprocess,tempfile,os,argparse
parser=argparse.ArgumentParser();parser.add_argument('--runtime-inputs-only',action='store_true');settings=parser.parse_args()
native=pathlib.Path(__file__).resolve().parent;repo=native.parents[2];h=pathlib.Path(os.environ['RATTLE_HOME']).resolve();root=h/'toolchain/root';w=pathlib.Path(tempfile.mkdtemp(prefix='mysql-native-boundary-'));name='mysql_native_boundary';stage=w/name;stem=str(w/'consumer');compiler=str(h/'bin/rattle')
assert (native/'plan.rs').read_bytes()==(native.parent/'src/plan.rs').read_bytes(), 'legacy plan mirror differs from shared plan'
subprocess.run([str(repo/'scripts/stage'),str(stage),str(native/'main.rs'),'db'],cwd=repo,check=True)
def run(args):
 print('STEP',args[0],flush=True);subprocess.run([compiler]+args,cwd=root,check=True)
def configured(step):
 args=(h/f'toolchain/steps/{step}.args').read_text().splitlines();args=[a.replace('@NAME@',name).replace('@OUT@',stem).replace('@ROOT@',str(stage/'src/main.rs')) for a in args if a!='@EXTRA@']
 for i in range(len(args)-1):
  if args[i]=='--threads':args[i+1]='1'
 if step=='theorem':
  for folder,option in [('proofs','--antt'),('specs','--spec'),('lemmas','--spec')]:
   for file in sorted((stage/folder).rglob('*.antt')):args += [option,('Lemmas/' if folder=='lemmas' else '')+str(file.relative_to(stage/folder))+'='+str(file)]
 return args
run(configured('bodies'))
run(['export',stem+'.rtb','--crate-name',name,'--output',stem+'.exports'])
run(['object',stem+'.rtb']+[str(p) for p in root.glob('bazel-out/k8-fastbuild/bin/library/*/*.rtg')]+['--crate-name',name,'--output',stem+'.o'])
run(['imports',stem+'.o','--crate-name',name,'--output',stem+'.imports.o'])
subprocess.run(['gcc','-pthread',str(native/'shim.c'),str(native.parent/'c/client.c'),'-I'+os.environ['MYSQL_INCLUDE_DIR'],stem+'.imports.o','-Wl,--no-as-needed','-L'+os.environ['MYSQL_LIB_DIR'],'-l:libmariadb.so.3','-o',stem+'.image'],check=True)
if settings.runtime_inputs_only:
 print('RUNTIME INPUTS ONLY: no theorem or verdict produced');print('OUTPUT',w);raise SystemExit(0)
raise SystemExit('Full shared-adapter theorem requires separate reviewed package/graph gate; use --runtime-inputs-only for diagnostics')
