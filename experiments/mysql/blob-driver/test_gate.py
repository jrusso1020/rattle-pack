import json,pathlib,tempfile,unittest
from unittest.mock import patch
import gate
class Checks(unittest.TestCase):
 def test_exact_receipt(self):
  good={'status':'passed','source':['head','tree'],'inventory':{'x':'hash'},'premises':gate.PREMISES,'checks':gate.CHECKS};gate.validate(good,['head','tree'],{'x':'hash'})
  for k,v in [('source',['old','tree']),('inventory',{}),('premises',[]),('checks',['theorem']),('status','diagnostic')]:
   bad=dict(good);bad[k]=v
   with self.assertRaises(RuntimeError):gate.validate(bad,['head','tree'],{'x':'hash'})
 def test_native_layout_refuses_missing_steps(self):
  with tempfile.TemporaryDirectory() as d:
   p=pathlib.Path(d)
   with self.assertRaises(RuntimeError):gate.native_layout(p)
   for name in ['bin/rattle','toolchain/steps/bodies.args','toolchain/steps/theorem.args','toolchain/steps/verdict.args']:
    (p/name).parent.mkdir(parents=True,exist_ok=True);(p/name).write_text('fixture')
   (p/'toolchain/root').mkdir();gate.native_layout(p)
   (p/'toolchain/steps/theorem.args').unlink()
   with self.assertRaises(RuntimeError):gate.native_layout(p)
 def test_main_only_and_fresh(self):
  with tempfile.TemporaryDirectory() as d:
   p=pathlib.Path(d)
   with patch.object(gate.subprocess,'run') as run:
    for phase in ['scalars','generated']:gate.after_phase(phase,p,p)
    run.assert_not_called()
    with self.assertRaises(RuntimeError):gate.after_phase('all',p,p)
    (p/'raw-blob').mkdir()
    with self.assertRaises(RuntimeError):gate.after_phase('main',p,p)
if __name__=='__main__':unittest.main()
