"""Opt-in complete package acceptance; never a runtime-only fallback."""
import os,pathlib,subprocess,tempfile,tarfile,shutil
repo=pathlib.Path(__file__).resolve().parents[2]
with tempfile.TemporaryDirectory(prefix='mysql-package-') as d:
 root=pathlib.Path(d);vendor=root/'vendor';vendor.mkdir()
 archive=root/'source.tar'
 with archive.open('wb') as f:subprocess.run(['git','archive','HEAD'],cwd=repo,stdout=f,check=True)
 with tarfile.open(archive) as f:f.extractall(vendor,filter='data')
 client=root/'consumer';shutil.copytree(vendor/'examples/native-mysql-consumer',client)
 flags=['--override_module=rattle='+os.environ['RATTLE'],'--override_module=rattle_pack='+str(vendor),'--define=checked=take','--jobs=1','--sandbox_default_allow_network=false']
 bazel=os.environ['BAZEL']
 subprocess.run([bazel,'build',*flags,'--nobuild','//:consumer'],cwd=client,check=True)
 subprocess.run([bazel,'build',*flags,'//:consumer'],cwd=client,check=True)
 binary=client/'bazel-bin/consumer';text=pathlib.Path(str(binary)+'.verdict.axioms').read_text()
 actual=sorted(s.split()[1].rstrip(',') for s in text.splitlines() if s.startswith('axiom '))
 expected=sorted('pack_mysql_native::boundary::'+x for x in ['mn_open','mn_close','mn_prepare','mn_bind','mn_execute','mn_scalar','mn_control','mn_rows'])
 assert actual==expected,(actual,expected)
 for mode in ['create','verify']:subprocess.run([str(binary),os.environ['MYSQL_TEST_PORT'],mode],check=True)
 print('PASS full package proof/exact eight premises/two-process persistence')
