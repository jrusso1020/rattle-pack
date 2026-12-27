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
