"""Full external acceptance; authenticated theorem/contracts cache, no unproved fallback."""
import os,pathlib,subprocess,tempfile,tarfile,shutil,json,hashlib,importlib.util
from phase_policy import PHASES,scenarios_for,receipt as phase_receipt
phase=os.environ.get('MYSQL_PROOF_PHASE')
if phase not in PHASES:raise RuntimeError('MYSQL_PROOF_PHASE must name one fixed phase')
repo=pathlib.Path(__file__).resolve().parents[2]
report=pathlib.Path(os.environ['TMPDIR']).parent/'mysql-proof-report';report.mkdir(exist_ok=True)
(report/'source.txt').write_text(subprocess.check_output(['git','rev-parse','HEAD','HEAD^{tree}'],cwd=repo,text=True))
files=subprocess.check_output(['git','ls-files'],cwd=repo,text=True).splitlines()
(report/'source-sha256.json').write_text(json.dumps({p:hashlib.sha256((repo/p).read_bytes()).hexdigest() for p in files if (repo/p).is_file()},indent=2))
reviewed_source=(report/'source.txt').read_text().splitlines()
reviewed_inventory=json.loads((report/'source-sha256.json').read_text())
def unchanged():
 if subprocess.check_output(['git','rev-parse','HEAD','HEAD^{tree}'],cwd=repo,text=True).splitlines()!=reviewed_source or any(hashlib.sha256((repo/n).read_bytes()).hexdigest()!=h for n,h in reviewed_inventory.items()):raise RuntimeError('reviewed source changed')
with tempfile.TemporaryDirectory(prefix='mysql-package-') as d:
 root=pathlib.Path(d);vendor=root/'vendor';vendor.mkdir();archive=root/'source.tar'
 with archive.open('wb') as f:subprocess.run(['git','archive','HEAD'],cwd=repo,stdout=f,check=True)
 (report/'source-archive-sha256.txt').write_text(hashlib.sha256(archive.read_bytes()).hexdigest()+'\n')
 with tarfile.open(archive) as f:f.extractall(vendor,filter='data')
 flags=['--override_module=rattle='+os.environ['RATTLE'],'--override_module=rattle_pack='+str(vendor),'--define=checked=take','--jobs=1','--sandbox_default_allow_network=false']
 cache=pathlib.Path(os.environ['BAZEL_DISK_CACHE'])
 if not cache.is_dir():raise RuntimeError('verified consumer seed missing; refusing cold package proof')
 flags+=['--disk_cache='+str(cache),'--nocache_test_results','--modify_execution_info=^(?!Rattle(Theorem|Contracts)$).*=+no-cache']
 for phase in [phase]:
  report=pathlib.Path(os.environ['TMPDIR']).parent/'mysql-proof-report'/phase;report.mkdir(exist_ok=True)
  import scenario_policy
  phase_report=report
  for scenario in (scenarios_for(phase) if scenarios_for(phase) else (() if phase=='driver' else (None,))):
   report=phase_report/'scenarios'/scenario if scenario is not None else phase_report
   report.mkdir(parents=True,exist_ok=True)
   client=root/('consumer-'+phase+('-'+scenario if scenario is not None else ''))
   if scenario is not None:
    scenario_policy.package(vendor/'examples/native-mysql-consumer',client,scenario)
   else:
    shutil.copytree(vendor/'examples/native-mysql-consumer',client)
   if scenario is None:
    template='scalar' if phase=='scalars' else 'generated'
    shutil.copy2(client/('src/'+template+'_main.rs'),client/'src/main.rs')
    shutil.copy2(client/(template+'.BUILD.bazel'),client/'BUILD.bazel')
   output_base=root/('bazel-output-'+phase+('-'+scenario if scenario is not None else ''))
   bazel=os.environ['BAZEL']; startup=['--batch','--output_base='+str(output_base)]
   try:
    with (report/'package-build.log').open('w') as log:
     subprocess.run([bazel,*startup,'build',*flags,'--nobuild','//:consumer'],cwd=client,stdout=log,stderr=subprocess.STDOUT,check=True)
     roots_text=subprocess.check_output([bazel,*startup,'cquery',*flags,'--output=starlark','--starlark:expr=[[f.path for f in target.files.to_list()], [f.path for f in target.output_groups._validation.to_list()] if hasattr(target.output_groups, "_validation") else []]','//:consumer'],cwd=client,text=True)
     (report/'configured-roots.json').write_text(roots_text)
     graph=subprocess.check_output([bazel,*startup,'aquery',*flags,'--output=jsonproto','--include_artifacts','--include_commandline','deps(//:consumer)'],cwd=client,text=True)
     (report/'configured-graph.json').write_text(graph)
     import importlib.util
     spec=importlib.util.spec_from_file_location('graph_check',repo/'experiments/mysql/native/graph_check.py');checker=importlib.util.module_from_spec(spec);spec.loader.exec_module(checker)
     closure=checker.validate(json.loads(roots_text),json.loads(graph))
     if scenario is not None:scenario_policy.validate_graph(scenario,closure)
     (report/'validated-closure.json').write_text(json.dumps(closure,indent=2))
     # Consumer/preflight action identity is compared here; Bazel validates input content.
     spec=importlib.util.spec_from_file_location('cache_watch',repo/'scripts/sqlite-cache-watch.py');watch=importlib.util.module_from_spec(spec);spec.loader.exec_module(watch)
     prime='@rattle_pack//ci:model-tests'
     prime_roots=subprocess.check_output([bazel,*startup,'cquery',*flags,'--output=starlark','--starlark:expr=[[f.path for f in target.files.to_list()], [f.path for f in target.output_groups._validation.to_list()] if hasattr(target.output_groups, "_validation") else []]',prime],cwd=client,text=True)
     prime_graph=subprocess.check_output([bazel,*startup,'aquery',*flags,'--output=jsonproto','--include_artifacts','--include_commandline','deps('+prime+')'],cwd=client,text=True)
     (report/'prime-roots.json').write_text(prime_roots);(report/'prime-graph.json').write_text(prime_graph)
     expected=watch.expected_from_graph((json.loads(roots_text),json.loads(graph)),(json.loads(prime_roots),json.loads(prime_graph)))
     (report/'expected-model-cache.json').write_text(json.dumps(expected,indent=2))
     spawn=report/'model-cache-preflight.json'
     watch.monitored([bazel,*startup,'build',*flags,'--execution_log_json_file='+str(spawn),prime],client,log,pathlib.Path(os.environ['RATTLE'])/'build/rattle',report,180)
     watch.require_hits(spawn.read_text(),expected)
     watch.monitored([bazel,*startup,'build',*flags,'//:consumer'],client,log,pathlib.Path(os.environ['RATTLE'])/'build/rattle',report,3900)
     binary=client/'bazel-bin/consumer';text=pathlib.Path(str(binary)+'.verdict.axioms').read_text()
     actual=sorted(s.split()[1].rstrip(',') for s in text.splitlines() if s.startswith('axiom '))
     expected=sorted('pack_mysql_native::boundary::'+x for x in ['mn_open','mn_close','mn_prepare','mn_bind','mn_execute','mn_scalar','mn_control','mn_rows','mn_insert_metadata'])
     if scenario is not None:expected=scenario_policy.premises_for(scenario)
     assert actual==expected,(actual,expected)
     if scenario=='savepoint_recovery':
      include=pathlib.Path('/usr/include/mariadb');lib=pathlib.Path('/usr/lib/x86_64-linux-gnu')
      if not (include/'mysql.h').is_file() or not (lib/'libmariadb.so.3').is_file():raise RuntimeError('existing Connector/C layout required for savepoint probe')
      probe=report/'savepoint-engine'
      subprocess.run(['cc','-std=c11','-Wall','-Wextra','-Werror','-I'+str(include),str(vendor/'experiments/mysql/c/test_savepoint_engine.c'),'-L'+str(lib),'-Wl,-rpath,'+str(lib),'-Wl,-l:libmariadb.so.3','-o',str(probe)],check=True,stdout=log,stderr=subprocess.STDOUT,timeout=30)
      subprocess.run([str(probe),os.environ['MYSQL_TEST_PORT']],check=True,stdout=log,stderr=subprocess.STDOUT,timeout=30)
     if scenario=='bulk_insert':
      import bulk_admission
      bulk_admission.check(binary,os.environ['MYSQL_TEST_PORT'],os.environ.get('MYSQL_CONTAINER',''),report,log,vendor)
     for mode in ['create','verify']:subprocess.run([str(binary),os.environ['MYSQL_TEST_PORT'],mode],stdout=log,stderr=subprocess.STDOUT,check=True)
     if scenario=='bulk_insert':
      container=os.environ.get('MYSQL_CONTAINER','')
      if not __import__('re').fullmatch(r'pack-native-mysql-[A-Za-z0-9_.-]+',container):raise RuntimeError('owned synthetic MySQL container required')
      physical=subprocess.check_output(['docker','exec',container,'mysql','-h127.0.0.1','-uroot','--batch','--raw','--skip-column-names','--database=public','-e',"SELECT id,value,IFNULL(optional,'NULL') FROM portable_bulk_rows ORDER BY id"],text=True,timeout=30)
      expected=''.join(f"{key}\t9\t{8 if key%2==0 else 'NULL'}\n" for key in range(1,18))
      if physical!=expected:raise RuntimeError('bulk count/rollback physical reopen mismatch')
      (report/'physical-rows.txt').write_text(physical)
     if scenario=='owned_version_delete':
      container=os.environ.get('MYSQL_CONTAINER','')
      if not __import__('re').fullmatch(r'pack-native-mysql-[A-Za-z0-9_.-]+',container):raise RuntimeError('owned synthetic MySQL container required')
      physical=subprocess.check_output(['docker','exec',container,'mysql','-h127.0.0.1','-uroot','--batch','--raw','--skip-column-names','--database=public','-e','SELECT id,owner,payload,version FROM portable_version_deletes ORDER BY id;SELECT id,value FROM portable_delete_audit ORDER BY id'],text=True,timeout=30)
      if physical!='7\t9\t70\t1\n101\t5\n':raise RuntimeError('version-delete physical rollback/reopen mismatch')
      (report/'physical-rows.txt').write_text(physical)
     if scenario is not None:
      unchanged();source=reviewed_source
      inventory=json.loads((phase_report.parent/'source-sha256.json').read_text())
      (report/'receipt.json').write_text(json.dumps(scenario_policy.receipt(scenario,source,inventory),sort_keys=True))
     else:
      from phase_policy import coverage_for
      (report/'receipt.json').write_text(json.dumps({'phase':phase,'source':subprocess.check_output(['git','rev-parse','HEAD','HEAD^{tree}'],cwd=repo,text=True).splitlines(),'inventory':json.loads((report.parent/'source-sha256.json').read_text()),'coverage':coverage_for(phase),'premises':actual,'modes':['create','verify'],'status':'passed'},sort_keys=True))
      (report/'acceptance.txt').write_text('PASS '+phase+' full conditional proof/exact nine premises/'+coverage_for(phase)+'\n')
   finally:
    for file in (client/'bazel-bin').rglob('*') if (client/'bazel-bin').exists() else []:
     if file.is_file() and (file.name.endswith('.axioms') or file.name.endswith('.verdict')):shutil.copy2(file,report/file.name)
   if scenario is not None:
    import scenario_cleanup
    scenario_cleanup.finish(root,output_base,client,report,scenario_policy.receipt(scenario,reviewed_source,reviewed_inventory),cache)
  report=phase_report
  if scenarios_for(phase):
   unchanged();source=reviewed_source;inventory=reviewed_inventory
   for name in scenarios_for(phase):
    value=json.loads((report/'scenarios'/name/'receipt.json').read_text())
    if value!=scenario_policy.receipt(name,source,inventory):raise RuntimeError('incomplete shard scenario')
  if phase=='driver':
   unchanged();source=reviewed_source;inventory=reviewed_inventory
   with (report/'additional-acceptance.log').open('w') as log:
    private_spec=importlib.util.spec_from_file_location('raw_blob_gate',repo/'experiments/mysql/blob-driver/gate.py');private_gate=importlib.util.module_from_spec(private_spec);private_spec.loader.exec_module(private_gate)
    private_gate.after_phase(phase,repo,report)
    typed_spec=importlib.util.spec_from_file_location('typed_gate',repo/'experiments/mysql/typed_gate.py');typed=importlib.util.module_from_spec(typed_spec);typed_spec.loader.exec_module(typed)
    if typed.enabled(os.environ.get('MYSQL_TYPED_INSERT_ACCEPTANCE','')):
     watch_spec=importlib.util.spec_from_file_location('cache_watch',repo/'scripts/sqlite-cache-watch.py');watch=importlib.util.module_from_spec(watch_spec);watch_spec.loader.exec_module(watch)
     typed.after_phase(phase,repo,report,root,vendor,flags,watch,log)
  unchanged()
  (report/'receipt.json').write_text(json.dumps(phase_receipt(phase,reviewed_source,reviewed_inventory),sort_keys=True))
  (report/'acceptance.txt').write_text('PASS fixed disjoint shard; independent conditional consumers; no combined theorem claim\n')
 (report.parent/'acceptance.txt').write_text('PASS selected phase independent conditional consumers/create/reopen; no combined proof claim\n')
