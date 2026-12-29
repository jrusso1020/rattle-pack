import pathlib,subprocess,tempfile,os,argparse
parser=argparse.ArgumentParser();parser.add_argument('--runtime-inputs-only',action='store_true');settings=parser.parse_args()
native=pathlib.Path(__file__).resolve().parent;repo=native.parents[2];h=pathlib.Path(os.environ['RATTLE_HOME']).resolve();root=h/'toolchain/root';w=pathlib.Path(tempfile.mkdtemp(prefix='sqlite-native-adapter-'));name='sqlite_native_adapter_test';stage=w/name;stem=str(w/'consumer');compiler=str(h/'bin/rattle')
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
subprocess.run(['gcc','-pthread',str(native/'shim.c'),stem+'.imports.o','-Wl,--no-as-needed','-l:libsqlite3.so.0','-o',stem+'.image'],check=True)
if settings.runtime_inputs_only:
 print('RUNTIME INPUTS ONLY: no theorem or verdict produced');print('OUTPUT',w);raise SystemExit(0)
run(configured('theorem'))
args=configured('verdict')+['--image',stem+'.image']
for operation in ['ps_open','ps_close','ps_prepare','ps_bind','ps_step','ps_copy','ps_finalize','ps_shape','ps_script','ps_in_transaction','ps_bind_blob','ps_copy_blob']:args+=['--axiom',name+'::boundary::'+operation]
run(args)
subprocess.run([stem+'.verdict',str(w/'consumer.db')],check=True)
print('PASS native shared Database/Session consumer; conditional verdict with named foreign contracts')
print('OUTPUT',w)
