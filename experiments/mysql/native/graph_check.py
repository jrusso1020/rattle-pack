"""Validate requested configured outputs, not every sibling listed by aquery."""
def validate(roots,graph,backend="mysql"):
 if backend not in ("mysql","sqlite"):raise ValueError("unsupported graph backend")
 from functools import cache
 def index(name):
  rows=graph[name];result={str(x['id']):x for x in rows}
  if len(result)!=len(rows):raise ValueError('duplicate '+name)
  return result
 fragments=index('pathFragments')
 @cache
 def path(i):
  f=fragments[str(i)];label=f['label']
  if not label or '/' in label or label in ('.','..'):raise ValueError('invalid path')
  return (path(f['parentId'])+'/' if f.get('parentId') else '')+label
 artifacts=index('artifacts');files={i:path(x['pathFragmentId']) for i,x in artifacts.items()}
 if len(set(files.values()))!=len(files):raise ValueError('ambiguous paths')
 sets=index('depSetOfFiles')
 @cache
 def inputs(i):
  s=sets[str(i)];return set(files[str(j)] for j in s.get('directArtifactIds',[])).union(*(inputs(j) for j in s.get('transitiveDepSetIds',[])))
 producers={}
 for action in graph['actions']:
  for i in action['outputIds']:
   output=files[str(i)]
   if output in producers and not (action['mnemonic'] in ('Symlink','SolibSymlink') and action==producers[output]):raise ValueError('ambiguous producer')
   producers[output]=action
 if not isinstance(roots,list) or len(roots)!=2 or any(not isinstance(x,list) or any(not isinstance(v,str) for v in x) for x in roots):raise ValueError('bad roots')
 defaults,validation=roots
 if len(defaults)!=2 or not any(x.endswith('/consumer') for x in defaults) or not any(x.endswith('/consumer.verdict.axioms') for x in defaults) or not validation:raise ValueError('missing default/validation roots')
 requested=defaults+validation
 if len(requested)!=len(set(requested)):raise ValueError('duplicate roots')
 seen=set();sources=set();actions=[];active=set()
 def visit(output):
  if output in seen:return
  if output in active:raise ValueError('cycle')
  active.add(output)
  if output not in producers:raise ValueError('missing producer '+output)
  a=producers[output];deps=set().union(*(inputs(i) for i in a.get('inputDepSetIds',[])))
  if not deps and a['mnemonic'] not in ('FileWrite','RepoMappingManifest','SourceSymlinkManifest','CppModuleMap'):raise ValueError('missing action inputs')
  for d in deps:
   if d.startswith('bazel-out/') or d in producers:visit(d)
   else:sources.add(d)
  actions.append((output,a));active.remove(output);seen.add(output)
 for output in requested:visit(output)
 def require(name,predicate):
  if not any(predicate(o,a) for o,a in actions):raise ValueError('missing required '+name)
 for package in ('pack_model','pack_db','pack_mysql_native' if backend=='mysql' else 'pack_sqlite'):
  require(package+' contracts',lambda o,a,p=package:a['mnemonic']=='RattleContracts' and o.endswith('/'+p+'.contracts'))
  require(package+' theorem',lambda o,a,p=package:a['mnemonic']=='RattleTheorem' and o.endswith('/'+p+'.theorem'))
  require(package+' typing',lambda o,a,p=package:a['mnemonic']=='RattleTyping' and o.endswith('/'+p+'.typing'))
  require(package+' tests',lambda o,a,p=package:a['mnemonic']=='RattleTheorem' and o.endswith('/'+p+'.tests.theorem'))
 if any('/pack_model.tests.linked-theorem' in x for x in seen):raise ValueError('unexpected linked model test obligation')
 require('consumer theorem',lambda o,a:a['mnemonic']=='RattleTheorem' and o.endswith('/consumer.crate.theorem'))
 require('type-checking consumer verdict',lambda o,a:a['mnemonic']=='RattleVerdict' and o.endswith('/consumer.verdict'))
 for source in (('experiments/mysql/native/shim.c','experiments/mysql/c/client.c') if backend=='mysql' else ('native/sqlite/adapter/shim.c',)):
  if not any(a['mnemonic']=='CppCompile' and any(x.endswith('/'+source) or x==source for x in set().union(*(inputs(i) for i in a.get('inputDepSetIds',[])))) for _,a in actions):raise ValueError('missing reachable C compile input '+source)
 return {'requested':requested,'reachable_outputs':sorted(seen),'source_inputs':sorted(sources)}
