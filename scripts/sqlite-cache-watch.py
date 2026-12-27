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

def expected_from_graph(graph):
 artifacts={str(x['id']):x for x in graph['artifacts']}
 fragments={str(x['id']):x for x in graph['pathFragments']}
 def path(i):
  f=fragments[str(i)];return (path(f['parentId'])+'/' if f.get('parentId') else '')+f['label']
 selected=[]
 for action in graph['actions']:
  args=action.get('arguments',[])
  if protected(args):selected.append({'commandArgs':args,'listedOutputs':sorted(path(artifacts[str(i)]['pathFragmentId']) for i in action['outputIds'])})
 if len(selected)!=2:raise ValueError('expected exactly model tests theorem and linked theorem')
 return selected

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
