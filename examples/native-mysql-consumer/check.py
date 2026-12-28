"""Full external native package acceptance; no cache or unproved fallback."""
import os,pathlib,subprocess,tempfile,tarfile,shutil,json,hashlib
repo=pathlib.Path(__file__).resolve().parents[2]
report=pathlib.Path(os.environ['TMPDIR']).parent/'mysql-proof-report';report.mkdir(exist_ok=True)
(report/'source.txt').write_text(subprocess.check_output(['git','rev-parse','HEAD','HEAD^{tree}'],cwd=repo,text=True))
files=subprocess.check_output(['git','ls-files'],cwd=repo,text=True).splitlines()
(report/'source-sha256.json').write_text(json.dumps({p:hashlib.sha256((repo/p).read_bytes()).hexdigest() for p in files if (repo/p).is_file()},indent=2))
with tempfile.TemporaryDirectory(prefix='mysql-package-') as d:
 root=pathlib.Path(d);vendor=root/'vendor';vendor.mkdir();archive=root/'source.tar'
 with archive.open('wb') as f:subprocess.run(['git','archive','HEAD'],cwd=repo,stdout=f,check=True)
 (report/'source-archive-sha256.txt').write_text(hashlib.sha256(archive.read_bytes()).hexdigest()+'\n')
 with tarfile.open(archive) as f:f.extractall(vendor,filter='data')
 client=root/'consumer';shutil.copytree(vendor/'examples/native-mysql-consumer',client)
 flags=['--override_module=rattle='+os.environ['RATTLE'],'--override_module=rattle_pack='+str(vendor),'--define=checked=take','--jobs=1','--sandbox_default_allow_network=false']
 bazel=os.environ['BAZEL']; startup=['--batch','--output_base='+str(root/'bazel-output')]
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
   (report/'validated-closure.json').write_text(json.dumps(closure,indent=2))
   subprocess.run([bazel,*startup,'build',*flags,'//:consumer'],cwd=client,stdout=log,stderr=subprocess.STDOUT,check=True)
   binary=client/'bazel-bin/consumer';text=pathlib.Path(str(binary)+'.verdict.axioms').read_text()
   actual=sorted(s.split()[1].rstrip(',') for s in text.splitlines() if s.startswith('axiom '))
   expected=sorted('pack_mysql_native::boundary::'+x for x in ['mn_open','mn_close','mn_prepare','mn_bind','mn_execute','mn_scalar','mn_control','mn_rows'])
   assert actual==expected,(actual,expected)
   for mode in ['create','verify']:subprocess.run([str(binary),os.environ['MYSQL_TEST_PORT'],mode],stdout=log,stderr=subprocess.STDOUT,check=True)
   (report/'acceptance.txt').write_text('PASS full package conditional build/exact eight premises/CRUD/no-op/rollback/poison/two-process persistence/shared bound ticket pages\n')
 finally:
  for file in (client/'bazel-bin').rglob('*') if (client/'bazel-bin').exists() else []:
   if file.is_file() and (file.name.endswith('.axioms') or file.name.endswith('.verdict')):shutil.copy2(file,report/file.name)
