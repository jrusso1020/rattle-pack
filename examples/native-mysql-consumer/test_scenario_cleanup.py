import json,os,pathlib,stat,tempfile,unittest
import scenario_cleanup as c

def fixture(root,scenario='crud'):
 out=root/('bazel-output-main-'+scenario);out.mkdir();client=root/('client-'+scenario);client.mkdir();report=root/('report-'+scenario);report.mkdir();expected={'scenario':scenario}
 (report/'receipt.json').write_text(json.dumps(expected))
 for name in ['consumer.verdict','consumer.verdict.axioms']:(report/name).write_text('actual '+name)
 return out,client,report,expected

class Cleanup(unittest.TestCase):
 def test_original_evidence_only_absent_intermediates_sequence(self):
  with tempfile.TemporaryDirectory() as d:
   root=pathlib.Path(d);cache=root/'cache';cache.mkdir();(cache/'seed').write_text('trusted');later=root/'typed-insert-output';later.mkdir()
   for scenario in ['crud','pages']:
    out,client,report,expected=fixture(root,scenario)
    c.finish(root,out,client,report,expected,cache);self.assertFalse(out.exists());self.assertEqual((report/'consumer.verdict').read_text(),'actual consumer.verdict');self.assertFalse((report/'accepted-artifacts').exists())
   self.assertEqual((cache/'seed').read_text(),'trusted');self.assertTrue(later.exists())
 def test_invalid_evidence_and_protected_paths_not_retired(self):
  for failure in ['missing-receipt','bad-receipt','missing-verdict','empty-axioms','mismatch','symlink','cache']:
   with self.subTest(failure=failure),tempfile.TemporaryDirectory() as d:
    root=pathlib.Path(d);out,client,report,expected=fixture(root)
    if failure=='missing-receipt':(report/'receipt.json').unlink()
    if failure=='bad-receipt':(report/'receipt.json').write_text('{}')
    if failure=='missing-verdict':(report/'consumer.verdict').unlink()
    if failure=='empty-axioms':(report/'consumer.verdict.axioms').write_bytes(b'')
    if failure=='mismatch':
     art=out/'bin';art.mkdir();(client/'bazel-bin').symlink_to(art);(art/'consumer.verdict').write_text('different')
    if failure=='symlink':real=root/'actual';out.rename(real);out.symlink_to(real,target_is_directory=True)
    with self.assertRaises((ValueError,OSError)):c.finish(root,out,client,report,expected,out if failure=='cache' else None)
    self.assertTrue(out.exists())
 def test_matching_built_and_unprivileged_readonly_external_symlink(self):
  self.assertNotEqual(os.geteuid(),0,'permission regression must run unprivileged')
  with tempfile.TemporaryDirectory() as d:
   root=pathlib.Path(d);out,client,report,expected=fixture(root);art=out/'bin';art.mkdir();(client/'bazel-bin').symlink_to(art)
   for name in ['consumer.verdict','consumer.verdict.axioms']:(art/name).write_bytes((report/name).read_bytes())
   external=root/'protected';external.mkdir();target=external/'seed';target.write_text('trusted');target.chmod(0o444);external.chmod(0o500)
   nested=out/'sandbox/readonly';nested.mkdir(parents=True);(nested/'file').write_text('materialized');(nested/'file').chmod(0o444);(nested/'external').symlink_to(external,target_is_directory=True);nested.chmod(0o500);nested.parent.chmod(0o500)
   before=(stat.S_IMODE(external.stat().st_mode),stat.S_IMODE(target.stat().st_mode),target.read_bytes());self.assertFalse(os.access(nested,os.W_OK))
   c.finish(root,out,client,report,expected,external);self.assertFalse(out.exists());self.assertEqual(before,(stat.S_IMODE(external.stat().st_mode),stat.S_IMODE(target.stat().st_mode),target.read_bytes()));external.chmod(0o700)
if __name__=='__main__':unittest.main()
