"""Fail-closed cache evidence and same-cgroup theorem monitor; not activation."""
import json,os,pathlib,time
SUFFIXES=('.tests.theorem','.tests.linked-theorem')
def option(args,name):
 if args.count(name)!=1:raise ValueError('missing/duplicate '+name)
 i=args.index(name)
 if i+1>=len(args):raise ValueError('missing option value')
 return args[i+1]
def protected(args):
 # A recognizable protected output with malformed flags is dangerous, not ignored.
 if '--output' not in args:
  if 'theorem' in args and any(x.endswith(SUFFIXES) for x in args):raise ValueError('missing output flag')
  return False
 output=option(args,'--output')
 if not output.endswith(SUFFIXES):return False
 if option(args,'--crate-name')!='pack_model':return False
 if 'theorem' not in args or '--tests' not in args:
  raise ValueError('ambiguous protected theorem command')
 return option(args,'--output')==output

def records(text):
 decoder=json.JSONDecoder();remaining=text.strip();out=[]
 while remaining:
  value,end=decoder.raw_decode(remaining)
  if not isinstance(value,dict):raise ValueError('SpawnExec must be object')
  out.append(value);remaining=remaining[end:].lstrip()
 return out

def require_hits(text,expected):
 """expected is audited raw commandArgs/listedOutputs from actual aquery, not normalized."""
 if not expected:raise ValueError('missing audited expectations')
 found=set()
 for item in records(text):
  args=item.get('commandArgs');outputs=item.get('listedOutputs')
  if not isinstance(args,list) or not all(isinstance(x,str) for x in args):raise ValueError('missing/malformed commandArgs')
  if not isinstance(outputs,list) or not all(isinstance(x,str) for x in outputs):raise ValueError('missing/malformed listedOutputs')
  if not protected(args):continue
  key=json.dumps({'commandArgs':args,'listedOutputs':outputs},sort_keys=True)
  allowed={json.dumps(e,sort_keys=True) for e in expected}
  if key not in allowed:raise ValueError('unexpected protected action identity')
  if key in found:raise ValueError('duplicate protected action record')
  if item.get('cacheHit') is not True or item.get('runner')!='disk cache hit' or item.get('status','')!='' or item.get('exitCode',0)!=0:
   raise ValueError('CACHE_MISS: protected action not successful disk cache hit')
  found.add(key)
 if found!={json.dumps(e,sort_keys=True) for e in expected}:raise ValueError('missing protected cache records')

def cgroup(path):
 lines=path.read_text().splitlines()
 values=[s[3:] for s in lines if s.startswith('0::')]
 if len(values)!=1 or not values[0].startswith('/'):raise ValueError('unified cgroup visibility unavailable')
 return values[0]

def scan(_pinned,proc=pathlib.Path('/proc')):
 own=cgroup(proc/'self/cgroup');seen=0
 if own=='/':raise ValueError('dedicated service cgroup required')
 for path in proc.iterdir():
  if not path.name.isdigit():continue
  try:
   group=cgroup(path/'cgroup')
   if group!=own and not group.startswith(own.rstrip('/')+'/'):continue
   # Do not resolve exe: a process may exit between proc reads. Exact protected
   # flags/output are matched conservatively regardless of executable identity.
   command=(path/'cmdline').read_bytes()
  except (FileNotFoundError,ProcessLookupError) as error:
   # A proc file can disappear at open (ENOENT) or during read (ESRCH).
   # Require the PID itself to be gone. Never hide other stat failures.
   try:path.stat()
   except (FileNotFoundError,ProcessLookupError):continue
   raise ValueError('process visibility incomplete') from error
  seen+=1
  args=command.rstrip(b'\0').decode().split('\0')
  if protected(args):raise RuntimeError('CACHE_MISS: protected model theorem process executing')
 if not seen:raise ValueError('cannot see own service processes')

MODEL='external/rattle_pack+/crates/db/model/pack_model.tests.'
OWNER='@@rattle_pack+//crates/db/model:pack_model.tests'

def ordinary_action(roots,graph,consumer):
 """Walk only requested files. aquery also lists unrequested sibling actions."""
 from functools import cache
 import re
 defaults,validations=roots
 if not all(isinstance(group,list) and all(isinstance(x,str) for x in group)
            for group in (defaults,validations)):
  raise ValueError('invalid configured output groups')
 requested=defaults+validations
 if len(set(requested))!=len(requested):raise ValueError('duplicate configured output')
 matches=[x for x in (validations if consumer else defaults) if x.endswith('/'+MODEL+'theorem')]
 if len(matches)!=1:raise ValueError('expected exactly one ordinary model test theorem')
 ordinary=matches[0]
 prefix=ordinary[:-len(MODEL+'theorem')]
 if not re.fullmatch(r'bazel-out/[^/]+/bin/',prefix):raise ValueError('unexpected theorem path')
 if consumer:
  if sorted(defaults)!=[prefix+'consumer',prefix+'consumer.verdict.axioms']:
   raise ValueError('missing consumer binary or verdict output')
 elif requested!=[ordinary]:raise ValueError('unexpected model-tests outputs')

 def index(name):
  rows=graph[name]
  result={row['id']:row for row in rows}
  if len(result)!=len(rows):raise ValueError('duplicate '+name+' id')
  return result
 fragments=index('pathFragments')
 @cache
 def path(i):
  f=fragments[i];label=f['label']
  if not label or '/' in label or label in ('.','..'):raise ValueError('invalid artifact path')
  return (path(f['parentId'])+'/' if f.get('parentId') else '')+label
 files={i:path(a['pathFragmentId']) for i,a in index('artifacts').items()}
 if len(set(files.values()))!=len(files):raise ValueError('ambiguous artifact paths')
 sets=index('depSetOfFiles')
 @cache
 def inputs(i):
  row=sets[i]
  return frozenset(files[j] for j in row.get('directArtifactIds',[])).union(
      *(inputs(j) for j in row.get('transitiveDepSetIds',[])))
 producers={}
 for action in graph['actions']:
  for i in action['outputIds']:
   output=files[i]
   # Bazel repeats identical symlink actions across configured targets.
   if output in producers and not (action['mnemonic'] in ('Symlink','SolibSymlink') and producers[output]==action):
    raise ValueError('ambiguous producer for '+output)
   producers[output]=action

 def dependencies(action):
  return frozenset().union(*(inputs(i) for i in action.get('inputDepSetIds',[])))

 seen=set()
 def visit(output):
  if output in seen:return
  if re.search(r'/pack_model\.tests\.(linked-theorem|contracts)(\.|$)',output):
   raise ValueError('linked test proof required; separate external producer needed')
  if output.endswith('/'+MODEL+'theorem') and output!=ordinary:
   raise ValueError('multiple required model test configurations')
  if output not in producers:raise ValueError('missing producer for '+output)
  action=producers[output]
  deps=dependencies(action)
  if not deps and action['mnemonic'] not in ('RepoMappingManifest','SourceSymlinkManifest','FileWrite','CppModuleMap'):
   raise ValueError('missing inputs for '+output)
  for dep in deps:
   if dep.startswith('bazel-out/') or dep in producers:visit(dep)
  seen.add(output)
 for output in requested:visit(output)

 action=producers[ordinary]
 args=action['arguments']
 outputs=sorted(files[i] for i in action['outputIds'])
 if (action['mnemonic']!='RattleTheorem' or index('targets')[action['targetId']]['label']!=OWNER
     or not isinstance(args,list) or not all(isinstance(x,str) for x in args)
     or not isinstance(action['actionKey'],str) or not action['actionKey'] or files[action['primaryOutputId']]!=ordinary
     or outputs!=[ordinary,ordinary+'.cache'] or not protected(args)
     or option(args,'--output')!=ordinary or args[1]!='theorem' or args.count('--tests')!=1):
  raise ValueError('unexpected ordinary model test identity')
 identity=(action['actionKey'],action['executionPlatform'],action.get('environmentVariables'),
           action.get('executionInfo'),dependencies(action))
 return {'commandArgs':args,'listedOutputs':outputs},identity

def expected_from_graph(consumer,preflight):
 required=ordinary_action(*consumer,consumer=True)
 if ordinary_action(*preflight,consumer=False)!=required:
  raise ValueError('model test identity differs between consumer and preflight')
 return [required[0]]

def monitored(command,cwd,log,pinned,report,seconds):
 import subprocess
 process=subprocess.Popen(command,cwd=cwd,stdout=log,stderr=subprocess.STDOUT)
 started=time.monotonic()
 try:
  while process.poll() is None:
   scan(pinned)
   if time.monotonic()-started>seconds:raise RuntimeError('cache preflight deadline')
   time.sleep(.02)
  if process.returncode:raise RuntimeError('Bazel failed')
 except BaseException as error:
  (report/'CACHE_MISS').write_text(str(error))
  process.kill();process.wait()
  raise
