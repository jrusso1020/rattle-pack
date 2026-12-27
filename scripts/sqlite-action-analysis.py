"""Public source-only action analysis. Never invokes a build or compiler."""
import argparse,hashlib,json,pathlib,subprocess,tempfile,shutil
BASE='683b00aee12ff617cc54cf2062858625fc659d32'
BRANCH='sqlite/package-action-analysis-1'
def validate(branch,base):
 if branch!=BRANCH or base!=BASE:raise ValueError('unexpected analysis branch/base')
def source_guard(repo):
 paths=['.', ':(exclude).github/workflows/sqlite-action-analysis.yml', ':(exclude)scripts/sqlite-action-analysis.py', ':(exclude)scripts/test-sqlite-action-analysis.py', ':(exclude)examples/native-package-consumer/ACTION-ANALYSIS.md']
 subprocess.run(['git','diff','--exit-code',BASE,'--',*paths],cwd=repo,check=True)
def command(bazel,verb,target,rattle,pack=None):
 if verb!='aquery':raise ValueError('only aquery is permitted')
 if target not in ('//ci:model-tests','@rattle_pack//ci:model-tests'):raise ValueError('unexpected target')
 args=[bazel,'aquery','--output=jsonproto','--include_artifacts','--include_commandline','--define=checked=take','--override_module=rattle='+rattle]
 if pack:args+=['--override_module=rattle_pack='+pack]
 return args+['deps('+target+')']
def actions(graph):
 # Retain raw graph IDs for provenance; action keys are Bazel's exact values.
 return [a for a in graph.get('actions',[]) if 'rattle' in a.get('mnemonic','').lower() and any(s in a.get('mnemonic','').lower() for s in ('check','theorem','typing','contracts'))]
def main():
 p=argparse.ArgumentParser();p.add_argument('--bazel',required=True);p.add_argument('--rattle',required=True);p.add_argument('--output',type=pathlib.Path,required=True);p.add_argument('--branch',required=True);p.add_argument('--base',required=True);a=p.parse_args();validate(a.branch,a.base)
 repo=pathlib.Path(__file__).resolve().parents[1]
 subprocess.run(['git','merge-base','--is-ancestor',BASE,'HEAD'],cwd=repo,check=True)
 source_guard(repo)
 a.output.mkdir(parents=True,exist_ok=False)
 provenance={'source_sha256':{name:hashlib.sha256((repo/name).read_bytes()).hexdigest() for name in subprocess.check_output(['git','ls-files'],cwd=repo,text=True).splitlines() if (repo/name).is_file()},'tool_sha256':{str(path):hashlib.sha256(path.read_bytes()).hexdigest() for path in [pathlib.Path(a.bazel),pathlib.Path(a.rattle)/'build/rattle']}}
 (a.output/'input-provenance.json').write_text(json.dumps(provenance,indent=2)+'\n')
 with tempfile.TemporaryDirectory(prefix='sqlite-action-analysis-') as d:
  external=pathlib.Path(d);(external/'MODULE.bazel').write_text('module(name="sqlite_acceptance")\nbazel_dep(name="rattle")\nbazel_dep(name="rattle_pack")\n')
  (external/'BUILD.bazel').write_text('')
  records={};graphs={}
  for mode,cwd,target in [('root',repo,'//ci:model-tests'),('external',external,'@rattle_pack//ci:model-tests')]:
   cmd=command(a.bazel,'aquery',target,a.rattle,str(repo) if mode=='external' else None)
   result=subprocess.run(cmd,cwd=cwd,capture_output=True,text=True)
   (a.output/(mode+'.stderr.txt')).write_text(result.stderr)
   (a.output/(mode+'.json')).write_text(result.stdout)
   result.check_returncode();graph=json.loads(result.stdout);selected=actions(graph)
   if not selected:raise RuntimeError('no matching proof actions; no compatibility conclusion')
   if any(not x.get("actionKey") for x in selected):raise RuntimeError("missing action keys")
   records[mode]=selected;graphs[mode]=graph
  def normalize(v):
   if isinstance(v,str):return v.replace(str(repo),'$PACK').replace(str(external),'$CLIENT').replace(a.rattle,'$RATTLE')
   if isinstance(v,list):return [normalize(x) for x in v]
   if isinstance(v,dict):return {k:normalize(x) for k,x in v.items()}
   return v
  comparison={'base':BASE,'head':subprocess.check_output(['git','rev-parse','HEAD','HEAD^{tree}'],cwd=repo,text=True).splitlines(),'compiler':'3237c1496bb7566637d2bacf51c67d8c984d4e56','bazel':'9.3.1','actions':normalize(records),'normalized_graphs':normalize(graphs),'equal_action_key_sets':{x.get('actionKey') for x in records['root']}=={x.get('actionKey') for x in records['external']},'interpretation':'Matching action keys are CANDIDATES ONLY, not cache compatibility or a hit. Input content digests and complete transitive tool/provenance equality require independent validation. Normalized paths explain differences and never replace raw action identity.'}
  comparison['raw_sha256']={n:hashlib.sha256((a.output/(n+'.json')).read_bytes()).hexdigest() for n in records}
  (a.output/'comparison.json').write_text(json.dumps(comparison,indent=2)+'\n')
if __name__=='__main__':main()
