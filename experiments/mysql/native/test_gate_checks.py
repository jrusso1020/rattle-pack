"""Pure configured-closure and containment negatives; no proof/build action."""
import importlib.util,pathlib,tempfile,copy
HERE=pathlib.Path(__file__).resolve().parent
def load(name):
 s=importlib.util.spec_from_file_location(name,HERE/(name+'.py'));m=importlib.util.module_from_spec(s);s.loader.exec_module(m);return m
g=load('graph_check');c=load('containment')
graph={'pathFragments':[],'artifacts':[],'depSetOfFiles':[],'actions':[]};ids={}
def file(path):
 if path in ids:return ids[path]
 parent=0
 for label in path.split('/'):
  i=len(graph['pathFragments'])+1;graph['pathFragments'].append({'id':i,'label':label,'parentId':parent});parent=i
 i=len(graph['artifacts'])+1;graph['artifacts'].append({'id':i,'pathFragmentId':parent});ids[path]=i;return i
def action(out,mnemonic,deps):
 i=len(graph['depSetOfFiles'])+1;graph['depSetOfFiles'].append({'id':i,'directArtifactIds':[file(p) for p in deps]})
 graph['actions'].append({'mnemonic':mnemonic,'outputIds':[file(out)],'inputDepSetIds':[i]})
base='bazel-out/test/bin/';proofs=[]
for package in ['pack_model','pack_db','pack_mysql_native']:
 for suffix,m in [('contracts','RattleContracts'),('theorem','RattleTheorem'),('typing','RattleTyping'),('tests.theorem','RattleTheorem')]:
  out=base+package+'.'+suffix;action(out,m,['source.rs']);proofs.append(out)
action(base+'consumer.crate.theorem','RattleTheorem',['source.rs']);proofs.append(base+'consumer.crate.theorem')
action(base+'connector.o','CppCompile',['external/rattle_pack+/experiments/mysql/c/client.c'])
action(base+'shim.o','CppCompile',['external/rattle_pack+/experiments/mysql/native/shim.c'])
action(base+'consumer.verdict','RattleVerdict',proofs+[base+'connector.o',base+'shim.o'])
action(base+'consumer','Symlink',[base+'consumer.verdict']);action(base+'consumer.verdict.axioms','FileWrite',[base+'consumer.verdict'])
roots=[[base+'consumer',base+'consumer.verdict.axioms'],[base+'pack_model.tests.theorem']]
g.validate(roots,graph)
for mode in ['missing','ambiguous','disconnected','linked','cycle','artifact','not-compiled']:
 bad=copy.deepcopy(graph)
 if mode=='missing':bad['actions']=bad['actions'][1:]
 if mode=='ambiguous':bad['actions'].append(copy.deepcopy(bad['actions'][0]))
 if mode=='disconnected':bad['actions'][-3]['inputDepSetIds']=[]
 if mode=='cycle':bad['depSetOfFiles'][0]['directArtifactIds']=[bad['actions'][0]['outputIds'][0]]
 if mode=='artifact':bad['actions'][0]['outputIds']=[999999]
 if mode=='not-compiled':
  for action in bad['actions']:
   if action['mnemonic']=='CppCompile':action['mnemonic']='FileWrite'
 if mode=='linked':roots_bad=[roots[0],roots[1]+[base+'pack_model.tests.linked-theorem']]
 try:g.validate(roots_bad if mode=='linked' else roots,bad)
 except (ValueError,KeyError):pass
 else:raise AssertionError('bad graph accepted '+mode)
with tempfile.TemporaryDirectory() as d:
 proc=pathlib.Path(d)
 def pid(n,parent,group):
  p=proc/str(n);p.mkdir();(p/'stat').write_text(f'{n} (name) S {parent} 0');(p/'cgroup').write_text('0::'+group+'\n');(p/'cmdline').write_bytes(b'process\0')
 pid(10,1,'/service');pid(11,10,'/service');(proc/'12').mkdir();(proc/'12/stat').write_text('12 (outside) S 1 0');known=set();c.scan(10,'/service',known,proc)
 (proc/'11/stat').write_text('11 (name) S 1 0') # tracked even after reparent
 (proc/'11/cgroup').write_text('0::/escaped\n')
 try:c.scan(10,'/service',known,proc)
 except ValueError:pass
 else:raise AssertionError('escaped child accepted')
 (proc/'11/cgroup').unlink()
 try:c.scan(10,'/service',known,proc)
 except ValueError:pass
 else:raise AssertionError('live invisible child accepted')
 import shutil
 # A never-seen missing root must fail, even if another process is visible.
 try:c.scan(99,'/service',set(),proc)
 except ValueError:pass
 else:raise AssertionError('initial missing root accepted')
 (proc/'11/cgroup').write_text('0::/service\n')
 shutil.rmtree(proc/'10') # normal root exit after previous successful validation
 c.scan(10,'/service',known,proc) # still checks known reparented live child
 (proc/'11/cgroup').write_text('0::/escaped\n')
 try:c.scan(10,'/service',known,proc)
 except ValueError:pass
 else:raise AssertionError('root exit hid escaped known child')
 shutil.rmtree(proc/'11');c.scan(10,'/service',known,proc)
print('PASS closure required outputs/ambiguity/missing inputs and descendant escape/live/dead races')
