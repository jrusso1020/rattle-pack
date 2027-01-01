import json,pathlib,tempfile,unittest
from unittest.mock import patch
import scenario_cleanup as c
class Cleanup(unittest.TestCase):
 def test_sequential_retirement_preserves_cache_later_gates_and_evidence(self):
  with tempfile.TemporaryDirectory() as d:
   root=pathlib.Path(d);cache=root/'cache';cache.mkdir();(cache/'seed').write_text('trusted')
   later=root/'typed-insert-output';later.mkdir()
   for scenario in ['crud','pages']:
    out=root/('bazel-output-main-'+scenario);art=out/'bin';art.mkdir(parents=True)
    client=root/('client-'+scenario);client.mkdir();(client/'bazel-bin').symlink_to(art)
    report=root/('report-'+scenario);report.mkdir();expected={'scenario':scenario};(report/'receipt.json').write_text(json.dumps(expected))
    for n in ['consumer','consumer.crate.theorem','consumer.verdict','consumer.verdict.axioms','consumer.shim.so']:(art/n).write_text(n)
    c.finish(root,out,client,report,expected,cache);self.assertFalse(out.exists());self.assertTrue((report/'accepted-artifacts/consumer.shim.so').is_file())
   self.assertEqual((cache/'seed').read_text(),'trusted');self.assertTrue(later.exists())
 def test_failures_do_not_retire_output(self):
  for failure in ['receipt','missing','copy','symlink']:
   with self.subTest(failure=failure),tempfile.TemporaryDirectory() as d:
    root=pathlib.Path(d);out=root/'bazel-output-main-crud';out.mkdir();art=out/'bin';art.mkdir();client=root/'client';client.mkdir();(client/'bazel-bin').symlink_to(art);report=root/'report';report.mkdir();expected={'scenario':'crud'}
    (report/'receipt.json').write_text(json.dumps({} if failure=='receipt' else expected))
    for n in ['consumer','consumer.crate.theorem','consumer.verdict','consumer.verdict.axioms']:(art/n).write_text(n)
    if failure=='missing':(art/'consumer.verdict').unlink()
    if failure=='symlink':real=root/'actual';out.rename(real);out.symlink_to(real,target_is_directory=True)
    if failure=='copy':
     with patch.object(c.shutil,'copy2',side_effect=OSError('disk full')):
      with self.assertRaises(OSError):c.finish(root,out,client,report,expected)
    else:
     with self.assertRaises(ValueError):c.finish(root,out,client,report,expected)
    self.assertTrue(out.exists())
if __name__=='__main__':unittest.main()
