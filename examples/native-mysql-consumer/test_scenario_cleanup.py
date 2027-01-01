import json,pathlib,tempfile,unittest,os,stat,hashlib
from unittest.mock import patch
import scenario_cleanup as c
def dependency_graph(client,out,report):
 (out/'bazel-out').mkdir();(client/'bazel-out').symlink_to(out/'bazel-out');paths=[]
 for package in ['pack_model','pack_db','pack_mysql_native']:
  for suffix in ['contracts','theorem','typing','tests.theorem']:
   name='bazel-out/k8-fastbuild/bin/dependencies/'+package+'.'+suffix
   target=client/name;target.parent.mkdir(parents=True,exist_ok=True);target.write_text(name);paths.append(name)
 (report/'validated-closure.json').write_text(json.dumps({'reachable_outputs':paths}))
 return paths

class Cleanup(unittest.TestCase):
 def test_sequential_retirement_preserves_cache_later_gates_and_evidence(self):
  with tempfile.TemporaryDirectory() as d:
   root=pathlib.Path(d);cache=root/'cache';cache.mkdir();(cache/'seed').write_text('trusted')
   later=root/'typed-insert-output';later.mkdir()
   for scenario in ['crud','pages']:
    out=root/('bazel-output-main-'+scenario);art=out/'bin';art.mkdir(parents=True)
    client=root/('client-'+scenario);client.mkdir();(client/'bazel-bin').symlink_to(art)
    report=root/('report-'+scenario);report.mkdir();expected={'scenario':scenario};(report/'receipt.json').write_text(json.dumps(expected))
    for n in ['consumer','consumer.crate.theorem','consumer.crate.typing','consumer.crate.contracts','consumer.verdict','consumer.verdict.axioms','consumer.shim.so']:(art/n).write_text(n)
    proofs=dependency_graph(client,out,report)
    c.finish(root,out,client,report,expected,cache);self.assertFalse(out.exists());self.assertIn('consumer.shim.so',json.loads((report/'accepted-artifacts/manifest.json').read_text())['files']);self.assertFalse((report/'accepted-artifacts/consumer.crate.theorem').exists());self.assertEqual(json.loads((report/'accepted-artifacts/manifest.json').read_text())['files']['consumer.crate.theorem'],{'sha256':hashlib.sha256(b'consumer.crate.theorem').hexdigest(),'size':len(b'consumer.crate.theorem')})
    manifest=json.loads((report/'accepted-artifacts/manifest.json').read_text());self.assertEqual(len(manifest['dependency_proofs']),12)
    for name,record in manifest['dependency_proofs'].items():self.assertEqual(record,{'sha256':hashlib.sha256(name.encode()).hexdigest(),'size':len(name)})
   self.assertEqual((cache/'seed').read_text(),'trusted');self.assertTrue(later.exists())
 def test_failures_do_not_retire_output(self):
  for failure in ['receipt','missing','empty','graph','ungraphed_tests','own_typing','own_contracts','dep_empty','dep_escape','copy','symlink']:
   with self.subTest(failure=failure),tempfile.TemporaryDirectory() as d:
    root=pathlib.Path(d);out=root/'bazel-output-main-crud';out.mkdir();art=out/'bin';art.mkdir();client=root/'client';client.mkdir();(client/'bazel-bin').symlink_to(art);report=root/'report';report.mkdir();expected={'scenario':'crud'}
    (report/'receipt.json').write_text(json.dumps({} if failure=='receipt' else expected))
    for n in ['consumer','consumer.crate.theorem','consumer.crate.typing','consumer.crate.contracts','consumer.verdict','consumer.verdict.axioms']:(art/n).write_text(n)
    proofs=dependency_graph(client,out,report)
    if failure=='missing':(art/'consumer.verdict').unlink()
    if failure=='ungraphed_tests':(art/'consumer.tests.theorem').write_bytes(b'')
    if failure=='own_typing':(art/'consumer.crate.typing').write_bytes(b'')
    if failure=='own_contracts':(art/'consumer.crate.contracts').write_bytes(b'')
    if failure=='empty':(art/'consumer.crate.theorem').write_bytes(b'')
    if failure=='graph':(report/'validated-closure.json').write_text('{"reachable_outputs":[]}')
    if failure=='dep_empty':(client/proofs[0]).write_bytes(b'')
    if failure=='dep_escape':
     target=client/proofs[0];target.unlink();external=root/'external-proof';external.write_text('protected');target.symlink_to(external)
    if failure=='symlink':real=root/'actual';out.rename(real);out.symlink_to(real,target_is_directory=True)
    if failure=='copy':
     with patch.object(c.shutil,'copy2',side_effect=OSError('disk full')):
      with self.assertRaises(OSError):c.finish(root,out,client,report,expected)
    else:
     with self.assertRaises(ValueError):c.finish(root,out,client,report,expected)
    self.assertTrue(out.exists())
class EmptyTests(unittest.TestCase):
 def test_graph_declared_empty_tests_are_retained_not_exempted(self):
  with tempfile.TemporaryDirectory() as d:
   root=pathlib.Path(d);out=root/'bazel-output-main-crud';art=out/'bin';art.mkdir(parents=True);client=root/'client';client.mkdir();(client/'bazel-bin').symlink_to(art);report=root/'report';report.mkdir();expected={'scenario':'crud'};(report/'receipt.json').write_text(json.dumps(expected))
   for name in ['consumer','consumer.crate.theorem','consumer.crate.typing','consumer.crate.contracts','consumer.verdict','consumer.verdict.axioms']:(art/name).write_text(name)
   paths=dependency_graph(client,out,report)
   own='bazel-out/k8-fastbuild/bin/consumer.tests.theorem';(client/own).write_bytes(b'');(art/'consumer.tests.theorem').symlink_to(client/own)
   for name in paths:
    if name.endswith('.tests.theorem'):(client/name).write_bytes(b'')
   (report/'validated-closure.json').write_text(json.dumps({'reachable_outputs':paths+[own]}))
   c.finish(root,out,client,report,expected)
   manifest=json.loads((report/'accepted-artifacts/manifest.json').read_text());self.assertEqual(manifest['files']['consumer.tests.theorem'],{'sha256':hashlib.sha256(b'').hexdigest(),'size':0});self.assertEqual(len(manifest['dependency_proofs']),12)
   self.assertEqual(sum(v['size']==0 for v in manifest['dependency_proofs'].values()),3)
class ReadOnlyDirectories(unittest.TestCase):
 def test_unprivileged_readonly_tree_and_external_symlink(self):
  self.assertNotEqual(os.geteuid(),0,'permission regression must run unprivileged')
  with tempfile.TemporaryDirectory() as d:
   root=pathlib.Path(d);out=root/'bazel-output-main-crud';art=out/'bin';art.mkdir(parents=True)
   client=root/'client';client.mkdir();(client/'bazel-bin').symlink_to(art)
   report=root/'report';report.mkdir();expected={'scenario':'crud'};(report/'receipt.json').write_text(json.dumps(expected))
   for n in ['consumer','consumer.crate.theorem','consumer.crate.typing','consumer.crate.contracts','consumer.verdict','consumer.verdict.axioms']:(art/n).write_text(n)
   proofs=dependency_graph(client,out,report)
   external=root/'protected';external.mkdir();target=external/'seed';target.write_text('trusted');target.chmod(0o444);external.chmod(0o500)
   sandbox=out/'sandbox';nested=sandbox/'readonly';nested.mkdir(parents=True);(nested/'file').write_text('materialized');(nested/'file').chmod(0o444);(nested/'external').symlink_to(external,target_is_directory=True)
   nested.chmod(0o500);sandbox.chmod(0o500)
   before=(stat.S_IMODE(external.stat().st_mode),stat.S_IMODE(target.stat().st_mode),target.read_bytes())
   self.assertFalse(os.access(nested,os.W_OK))
   c.finish(root,out,client,report,expected,external)
   self.assertFalse(out.exists());self.assertEqual(before,(stat.S_IMODE(external.stat().st_mode),stat.S_IMODE(target.stat().st_mode),target.read_bytes()))
   self.assertTrue((report/'accepted-artifacts/consumer.verdict').is_file());self.assertFalse((report/'accepted-artifacts/consumer.crate.theorem').exists());self.assertEqual(json.loads((report/'accepted-artifacts/manifest.json').read_text())['files']['consumer.crate.theorem'],{'sha256':hashlib.sha256(b'consumer.crate.theorem').hexdigest(),'size':len(b'consumer.crate.theorem')})
   external.chmod(0o700)
if __name__=='__main__':unittest.main()
