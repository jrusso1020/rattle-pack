import json,pathlib,tempfile,unittest
from unittest.mock import patch
import gate
class Checks(unittest.TestCase):
 def test_exact_receipt(self):
  good={'status':'passed','source':['head','tree'],'inventory':{'x':'hash'},'premises':gate.PREMISES,'checks':gate.CHECKS};gate.validate(good,['head','tree'],{'x':'hash'})
  for k,v in [('source',['old','tree']),('inventory',{}),('premises',[]),('checks',['theorem']),('status','diagnostic')]:
   bad=dict(good);bad[k]=v
   with self.assertRaises(RuntimeError):gate.validate(bad,['head','tree'],{'x':'hash'})
 def test_physical_sql_refuses_corrupt_metadata_or_null(self):
  expected='1\t4\t00FF8000\n2\t0\t\n3\tNULL\tNULL\nraw_blobs\tblob\tNULL\nraw_large\tblob\tNULL\n4096\n0\n2\n5C7830306666\t6\n'
  with tempfile.TemporaryDirectory() as d,patch.dict(gate.os.environ,{'MYSQL_CONTAINER':'pack-native-mysql-fixture'}):
   p=pathlib.Path(d)
   with patch.object(gate.subprocess,'check_output',return_value=expected):gate.physical_sql(p)
   for bad in [expected.replace('raw_blobs\tblob','raw_blobs\ttext'),expected.replace('3\tNULL\tNULL','3\t0\t')]:
    with patch.object(gate.subprocess,'check_output',return_value=bad):
     with self.assertRaises(RuntimeError):gate.physical_sql(p)
 def test_native_layout_refuses_missing_steps(self):
  with tempfile.TemporaryDirectory() as d:
   p=pathlib.Path(d)
   with self.assertRaises(RuntimeError):gate.native_layout(p)
   for name in ['bin/rattle','toolchain/steps/bodies.args','toolchain/steps/theorem.args','toolchain/steps/verdict.args']:
    (p/name).parent.mkdir(parents=True,exist_ok=True);(p/name).write_text('fixture')
   (p/'toolchain/root').mkdir();gate.native_layout(p)
   (p/'toolchain/steps/theorem.args').unlink()
   with self.assertRaises(RuntimeError):gate.native_layout(p)
 def test_driver_only_and_fresh(self):
  with tempfile.TemporaryDirectory() as d:
   p=pathlib.Path(d)
   with patch.object(gate.subprocess,'run') as run:
    for phase in ['main','associations','nested','savepoint','owned','scalars','generated']:gate.after_phase(phase,p,p)
    run.assert_not_called()
    with self.assertRaises(RuntimeError):gate.after_phase('all',p,p)
    (p/'raw-blob').mkdir()
    with self.assertRaises(RuntimeError):gate.after_phase('driver',p,p)
if __name__=='__main__':unittest.main()
