import json,pathlib,subprocess,tempfile,unittest
from unittest.mock import patch
import bulk_admission as p
class Checks(unittest.TestCase):
 def test_success_and_required_negative_failures(self):
  for failure in [None,'mdl','reject','mutation','setup']:
   with self.subTest(failure=failure),tempfile.TemporaryDirectory() as d:
    root=pathlib.Path(d);values=['','MyISAM\n','0\n0\n','','1\n','0\n0\n','','InnoDB\n0\n']
    if failure=='mutation':values[2]='1\n0\n'
    if failure=='setup':values[1]='InnoDB\n'
    def run(command,**kw):
     self.assertTrue(kw['check'])
     if (failure=='mdl' and command[0].endswith('bulk-mdl-engine')) or (failure=='reject' and command[-1]=='reject'):raise subprocess.CalledProcessError(1,command)
    with patch.object(p.pathlib.Path,'is_file',return_value=True),patch.object(p.subprocess,'check_output',side_effect=values),patch.object(p.subprocess,'run',side_effect=run) as calls:
     if failure:
      with self.assertRaises((RuntimeError,subprocess.CalledProcessError)):p.check(root/'consumer','3306','pack-native-mysql-test',root,None,root)
      self.assertFalse((root/'bulk-admission.json').exists())
     else:
      p.check(root/'consumer','3306','pack-native-mysql-test',root,None,root)
      self.assertTrue(all(json.loads((root/'bulk-admission.json').read_text()).values()))
      self.assertEqual(sum(c.args[0][-1]=='reject' for c in calls.call_args_list),2)
 def test_unowned_container_rejected(self):
  with self.assertRaises(RuntimeError):p.check(None,'3306','production',None,None,None)
if __name__=='__main__':unittest.main()
