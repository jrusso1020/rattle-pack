import pathlib,importlib.util,tempfile,os,unittest
from unittest.mock import patch
spec=importlib.util.spec_from_file_location('typed_gate',pathlib.Path(__file__).with_name('typed_gate.py'));g=importlib.util.module_from_spec(spec);spec.loader.exec_module(g)
class Checks(unittest.TestCase):
 def test_receipt_and_flag(self):
  self.assertEqual(len(g.PREMISES),21)
  self.assertIn('pack_mysql_typed::tx_boundary::mn_tx_active',g.PREMISES)
  self.assertIn('pack_mysql_typed::boundary::mn_rows',g.PREMISES)
  value={'kind':'typed_insert','status':'passed','source':['head','tree'],'inventory':{'x':'hash'},'premises':g.PREMISES,'checks':g.CHECKS};g.validate(value,['head','tree'],{'x':'hash'})
  for k,bad in [('source',['old','tree']),('inventory',{}),('premises',[]),('checks',['analysis']),('status','diagnostic')]:
   other=dict(value);other[k]=bad
   with self.assertRaises(ValueError):g.validate(other,['head','tree'],{'x':'hash'})
  with self.assertRaises(ValueError):g.enabled('all')
 def test_driver_only(self):
  with patch.dict(os.environ,{'MYSQL_TYPED_INSERT_ACCEPTANCE':'1'}),patch.object(g.subprocess,'run') as run:
   for phase in ['main','associations','nested','savepoint','owned','scalars','generated']:g.after_phase(phase,None,None,None,None,None,None,None)
   run.assert_not_called()
if __name__=='__main__':unittest.main()
