import importlib.util,pathlib,json,tempfile
s=importlib.util.spec_from_file_location('watch',pathlib.Path(__file__).with_name('sqlite-cache-watch.py'));m=importlib.util.module_from_spec(s);s.loader.exec_module(m)
args=['/pin/rattle','theorem','--crate-name','pack_model','--tests','--output','out/pack_model.tests.theorem']
e={'commandArgs':args,'listedOutputs':['out/pack_model.tests.theorem']}
good={**e,'cacheHit':True,'runner':'disk cache hit','status':'','exitCode':0}
m.require_hits(json.dumps(good),[e])
for bad in ['', '{', '[]',json.dumps({}),json.dumps({**good,'cacheHit':False}),json.dumps({**good,'runner':'remote cache hit'}),json.dumps({**good,'exitCode':1}),json.dumps({**good,'status':'error'}),json.dumps({**good,'listedOutputs':['wrong']}),json.dumps(good)+json.dumps(good)]:
 try:m.require_hits(bad,[e])
 except (ValueError,TypeError):pass
 else:raise AssertionError('unsafe/missing record accepted')
assert m.protected(args)
assert not m.protected(['/pin/rattle','typing','--crate-name','pack_model','--output','ordinary.typing'])
try:m.protected(['theorem','--output','x.tests.theorem'])
except ValueError:pass
else:raise AssertionError('ambiguous flags ignored')
with tempfile.TemporaryDirectory() as d:
 p=pathlib.Path(d);(p/'self').mkdir();(p/'self/cgroup').write_text('0::/service\n');(p/'1').mkdir();(p/'1/cgroup').write_text('0::/service\n')
 try:m.scan('/missing',p)
 except ValueError:pass
 else:raise AssertionError('missing process visibility accepted')
print('PASS strict hits, malformed/missing/duplicate/remote/error negatives and visibility fail-closed')

# Linux may report ESRCH during a read or ENOENT while opening the file.
import errno,shutil,unittest
from unittest.mock import patch
check=unittest.TestCase()
with tempfile.TemporaryDirectory() as d:
 p=pathlib.Path(d)
 for pid in ('self','1','2'):
  (p/pid).mkdir();(p/pid/'cgroup').write_text('0::/service\n')
  (p/pid/'cmdline').write_bytes(b'ordinary\0')
 for leaf,method in [('cgroup','read_text'),('cmdline','read_bytes')]:
  original=getattr(pathlib.Path,method)
  def exiting(path):
   if path==p/'2'/leaf:
    if gone:shutil.rmtree(p/'2')
    raise OSError(code,'proc read')
   return original(path)
  with patch.object(pathlib.Path,method,exiting):
   for code in (errno.ESRCH,errno.ENOENT,errno.EACCES):
    gone=False
    with check.assertRaises(PermissionError if code==errno.EACCES else ValueError):
     m.scan('/unused',p)
    gone=True
    if code==errno.EACCES:
     with check.assertRaises(PermissionError):m.scan('/unused',p)
    else:m.scan('/unused',p)
    shutil.copytree(p/'1',p/'2')
 (p/'2/cgroup').write_text('malformed')
 with check.assertRaises(ValueError):m.scan('/unused',p)
 (p/'2/cgroup').write_text('0::/service/child\n')
 (p/'2/cmdline').write_bytes('\0'.join(args).encode())
 with check.assertRaisesRegex(RuntimeError,'CACHE_MISS'):m.scan('/unused',p)
 (p/'self/cgroup').unlink()
 with check.assertRaises(FileNotFoundError):m.scan('/unused',p)
print('PASS vanished PID races, live PID visibility, permissions, cgroups and protected child')

# The graph registers the linked action even when no requested output reads it.
from copy import deepcopy
base='bazel-out/k8-fastbuild/bin/'
ordinary=base+m.MODEL+'theorem'
files=[base+'consumer',base+'consumer.verdict.axioms',ordinary,ordinary+'.cache',
       base+m.MODEL+'linked-theorem',base+m.MODEL+'contracts.records','source.rs']
fragments=[]
def fragment(path):
 parent=0
 for label in path.split('/'):
  parent_id=parent
  parent=len(fragments)+1
  fragments.append(dict(id=parent,label=label,parentId=parent_id))
 return parent
theorem=dict(targetId=1,mnemonic='RattleTheorem',primaryOutputId=3,outputIds=[3,4],
             arguments=args[:-1]+[ordinary],inputDepSetIds=[1],actionKey='key',executionPlatform='host')
graph=dict(pathFragments=fragments,targets=[dict(id=1,label=m.OWNER)],
           artifacts=[dict(id=i,pathFragmentId=fragment(f)) for i,f in enumerate(files,1)],
           depSetOfFiles=[dict(id=1,directArtifactIds=[7]),dict(id=2,transitiveDepSetIds=[3]),
                          dict(id=3,directArtifactIds=[7])],
           actions=[theorem,dict(mnemonic='RattleVerdict',outputIds=[1,2],inputDepSetIds=[2]),
                    dict(mnemonic='RattleTheorem',outputIds=[5],inputDepSetIds=[1])])
consumer=([files[:2],[ordinary]],graph)
prime=([[ordinary],[]],graph)
expected=m.expected_from_graph(consumer,prime)
assert expected==[dict(commandArgs=theorem['arguments'],listedOutputs=files[2:4])]
m.require_hits(json.dumps({**good,**expected[0]}),expected)
with check.assertRaises(ValueError):m.require_hits(json.dumps(good),expected)
for item in (5,6,99):
 changed=deepcopy(consumer)
 changed[1]['depSetOfFiles'][2]['directArtifactIds'].append(item)
 with check.assertRaises((ValueError,KeyError)):m.expected_from_graph(changed,prime)
for groups in ([files[:2],[]],[files[:1],[ordinary]],[files[:2],[ordinary,ordinary]],None):
 with check.assertRaises((ValueError,TypeError)):m.expected_from_graph((groups,graph),prime)
for mutation in (dict(actionKey='other'),dict(arguments=args),dict(outputIds=[3]),
                 dict(inputDepSetIds=[]),dict(mnemonic='RattleContracts')):
 changed=deepcopy(prime)
 changed[1]['actions'][0].update(mutation)
 with check.assertRaises(ValueError):m.expected_from_graph(consumer,changed)
for actions in (graph['actions'][1:],graph['actions']+[theorem]):
 with check.assertRaises((ValueError,KeyError)):m.expected_from_graph(consumer,(prime[0],dict(graph,actions=actions)))
print('PASS required ordinary validation, unreachable siblings, linked/contract edges and identity drift')
