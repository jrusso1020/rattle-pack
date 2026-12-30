"""Exact owner-branch typed INSERT acceptance within the existing main guard."""
import os,pathlib,subprocess,json,hashlib,shutil
OLD=['mn_open','mn_close','mn_prepare','mn_bind','mn_execute','mn_scalar','mn_control','mn_rows','mn_insert_metadata']
PREMISES=sorted(['pack_mysql_native::boundary::'+n for n in OLD]+['pack_mysql_typed::boundary::'+n for n in OLD if n!='mn_rows']+['pack_mysql_typed::blob_boundary::'+n for n in ['mn_bind_blob','mn_blob']])
CHECKS=['analysis','authenticated_model_cache','conditional_build','exact_19_premises','native_typed_create','native_typed_verify','physical_sql','readback_failure_rollback','primary_key_metadata']
def enabled(value):
 if value not in ('','1'):raise ValueError('invalid typed INSERT mode')
 return value=='1'
def validate(value,source,inventory):
 if value!={'kind':'typed_insert','status':'passed','source':source,'inventory':inventory,'premises':PREMISES,'checks':CHECKS}:raise ValueError('missing, stale or incomplete typed INSERT receipt')
def after_phase(phase,repo,report,work,vendor,flags,watch,log):
 if phase not in ('main','scalars','generated'):raise ValueError('invalid phase')
 if not enabled(os.environ.get('MYSQL_TYPED_INSERT_ACCEPTANCE','')) or phase!='main':return
 dest=report/'typed-insert'
 if dest.exists():raise RuntimeError('fresh typed INSERT report required')
 dest.mkdir();source=subprocess.check_output(['git','rev-parse','HEAD','HEAD^{tree}'],cwd=repo,text=True).splitlines();inventory=json.loads((report.parent/'source-sha256.json').read_text())
 def unchanged():
  if source!=subprocess.check_output(['git','rev-parse','HEAD','HEAD^{tree}'],cwd=repo,text=True).splitlines() or any(hashlib.sha256((repo/n).read_bytes()).hexdigest()!=h for n,h in inventory.items()):raise RuntimeError('typed INSERT source changed')
 unchanged();example=vendor/'examples/native-mysql-typed-consumer'
 if json.loads((example/'premises.json').read_text())!=PREMISES:raise RuntimeError('typed INSERT premise scope changed')
 client=work/'typed-insert-consumer';shutil.copytree(example,client);bazel=os.environ['BAZEL'];startup=['--batch','--output_base='+str(work/'typed-insert-output')]
 def query(name,kind,*args):
  text=subprocess.check_output([bazel,*startup,kind,*flags,*args],cwd=client,text=True);(dest/(name+'-'+kind+'.json')).write_text(text);return json.loads(text)
 def analyze(name,target):
  roots=query(name,'cquery','--output=starlark','--starlark:expr=[[f.path for f in target.files.to_list()], [f.path for f in target.output_groups._validation.to_list()] if hasattr(target.output_groups, "_validation") else []]',target)
  graph=query(name,'aquery','--output=jsonproto','--include_artifacts','--include_commandline','deps('+target+')');return roots,graph
 subprocess.run([bazel,*startup,'build',*flags,'--nobuild','//:consumer'],cwd=client,stdout=log,stderr=subprocess.STDOUT,check=True)
 prime='@rattle_pack//ci:model-tests';expected=watch.expected_from_graph(analyze('consumer','//:consumer'),analyze('prime',prime));(dest/'expected-cache.json').write_text(json.dumps(expected));spawn=dest/'preflight.json'
 watch.monitored([bazel,*startup,'build',*flags,'--execution_log_json_file='+str(spawn),prime],client,log,pathlib.Path(os.environ['RATTLE'])/'build/rattle',dest,180);watch.require_hits(spawn.read_text(),expected)
 watch.monitored([bazel,*startup,'build',*flags,'//:consumer'],client,log,pathlib.Path(os.environ['RATTLE'])/'build/rattle',dest,3900)
 binary=client/'bazel-bin/consumer';axioms=pathlib.Path(str(binary)+'.verdict.axioms').read_text();actual=sorted(line.split()[1].rstrip(',') for line in axioms.splitlines() if line.startswith('axiom '));(dest/'actual.axioms').write_text(axioms)
 if actual!=PREMISES:raise RuntimeError('typed INSERT actual premises differ')
 for mode in ['create','verify']:subprocess.run([str(binary),os.environ['MYSQL_TEST_PORT'],mode],check=True,stdout=log,stderr=subprocess.STDOUT,timeout=30)
 sql="SELECT id,IFNULL(CAST(OCTET_LENGTH(payload) AS CHAR),'NULL'),IFNULL(HEX(payload),'NULL'),HEX(label),stamp,IFNULL(HEX(note),'NULL'),IFNULL(CAST(OCTET_LENGTH(note) AS CHAR),'NULL') FROM public.typed_blobs ORDER BY id;SELECT COUNT(*) FROM public.typed_wrong;SELECT COUNT(*) FROM public.typed_decode;SELECT COUNT(*) FROM public.typed_no_key;SELECT COUNT(*) FROM public.typed_text_key"
 physical=subprocess.check_output(['docker','exec',os.environ['MYSQL_CONTAINER'],'mysql','-h127.0.0.1','-uroot','--batch','--raw','--skip-column-names','-e',sql],text=True,timeout=30);(dest/'physical-sql.txt').write_text(physical)
 if physical!='1\t4\t00FF8000\t5C7830306666\t19\tNULL\tNULL\n2\t0\t\t66616C6C6261636B\t19\t\t0\n3\tNULL\tNULL\t66616C6C6261636B\t19\t6E6F7465646566\t7\n0\n0\n0\n0\n':raise RuntimeError('typed INSERT physical result differs')
 unchanged();value={'kind':'typed_insert','status':'passed','source':source,'inventory':inventory,'premises':actual,'checks':CHECKS};validate(value,source,inventory);(dest/'receipt.json').write_text(json.dumps(value,sort_keys=True))
