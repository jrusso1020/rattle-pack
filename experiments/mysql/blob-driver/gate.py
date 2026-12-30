"""Append private raw-driver acceptance only to the existing main phase."""
import hashlib,json,os,pathlib,subprocess,sys
PREMISES=sorted(['mysql_raw_blob::boundary::'+n for n in ['mn_open','mn_close','mn_prepare','mn_bind','mn_execute','mn_scalar','mn_control','mn_insert_metadata']]+['mysql_raw_blob::blob_boundary::'+n for n in ['mn_bind_blob','mn_blob']])
CHECKS=['theorem','typing','conditional_verdict','native_engine_create','native_engine_verify']
def validate(value,source,inventory):
 expected={'status':'passed','source':source,'inventory':inventory,'premises':PREMISES,'checks':CHECKS}
 if value!=expected:raise RuntimeError('missing, stale or incomplete raw BLOB acceptance')
def native_layout(home):
 layout=pathlib.Path(home)
 for name in ['bin/rattle','toolchain/steps/bodies.args','toolchain/steps/theorem.args','toolchain/steps/verdict.args']:
  if not (layout/name).is_file():raise RuntimeError('incomplete private native layout')
 if not (layout/'toolchain/root').is_dir():raise RuntimeError('missing private native root')
def after_phase(phase,repo,report):
 if phase not in ('main','scalars','generated'):raise RuntimeError('invalid fixed phase')
 if phase!='main':return
 folder=report/'raw-blob'
 if folder.exists():raise RuntimeError('fresh raw BLOB acceptance report required')
 source=subprocess.check_output(['git','rev-parse','HEAD','HEAD^{tree}'],cwd=repo,text=True).splitlines()
 inventory=json.loads((report.parent/'source-sha256.json').read_text())
 if any(hashlib.sha256((repo/n).read_bytes()).hexdigest()!=h for n,h in inventory.items()):raise RuntimeError('source inventory changed')
 home=os.environ.get('MYSQL_RAW_RATTLE_HOME')
 if not home:raise RuntimeError('pinned private native layout required')
 native_layout(home)
 subprocess.run([sys.executable,str(repo/'experiments/mysql/blob-driver/run.py'),str(folder)],check=True,env={**os.environ,'RATTLE_HOME':home,'MYSQL_RAW_BLOB_INVENTORY':str(report.parent/'source-sha256.json')})
 validate(json.loads((folder/'receipt.json').read_text()),source,inventory)
 if source!=subprocess.check_output(['git','rev-parse','HEAD','HEAD^{tree}'],cwd=repo,text=True).splitlines() or any(hashlib.sha256((repo/n).read_bytes()).hexdigest()!=h for n,h in inventory.items()):raise RuntimeError('source changed during raw BLOB acceptance')
