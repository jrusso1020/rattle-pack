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
