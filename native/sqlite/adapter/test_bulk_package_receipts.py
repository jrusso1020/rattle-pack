import ast,json,pathlib,tempfile,unittest
import bulk_package_receipts as p

def fixture(method):
    text=pathlib.Path(__file__).with_name('test_hosted_proof.py').read_text()
    tree=ast.parse(text.replace('h.NESTED_PREMISES',repr(p.proof.NESTED_PREMISES)).replace('h.BULK_PREMISES',repr(p.proof.BULK_PREMISES)))
    function=next(n for n in ast.walk(tree) if isinstance(n,ast.FunctionDef) and n.name==method)
    return ast.literal_eval(next(n.value for n in function.body if isinstance(n,ast.Assign) and any(isinstance(t,ast.Name) and t.id=='good' for t in n.targets)))

class Receipts(unittest.TestCase):
 def test_fixed_parallel_union(self):
  source=['head','tree'];inventory={'x':'hash'};premises=['exact']
  entries={
   'typed/typed-receipt.json':fixture('test_typed_receipt_rejects_missing_stale_or_partial'),
   'typed/nested-create/receipt.json':fixture('test_nested_receipt_rejects_missing_stale_and_partial'),
   'typed/savepoint-recovery/receipt.json':fixture('test_savepoint_receipt_rejects_missing_stale_and_partial'),
   'version-delete/receipt.json':fixture('test_version_delete_receipt_rejects_missing_stale_and_partial'),
   'bulk-insert/receipt.json':fixture('test_bulk_receipt_rejects_missing_stale_and_partial'),
  }
  with tempfile.TemporaryDirectory() as d:
   root=pathlib.Path(d)
   for name,v in entries.items():q=root/name;q.parent.mkdir(parents=True,exist_ok=True);q.write_text(json.dumps(v))
   def valid():p.validate(root,source,inventory,premises,'success','success','success')
   valid()
   for name in entries:
    q=root/name;good=q.read_text();q.unlink()
    with self.assertRaises(ValueError):valid()
    q.write_text(good)
    for key,bad in [('source',['stale','tree']),('inventory',{}),('checks',[]),('premises',[]),('status','failed')]:
     v=json.loads(good);v[key]=bad;q.write_text(json.dumps(v))
     with self.assertRaises(RuntimeError):valid()
    q.write_text(good)
   a=root/'typed/typed-receipt.json';b=root/'bulk-insert/receipt.json';av=a.read_text();bv=b.read_text();a.write_text(bv);b.write_text(av)
   with self.assertRaises(RuntimeError):valid()
   a.write_text(av);b.write_text(bv);valid()
   for results in [('success','skipped'),('failure','success')]:
    with self.assertRaises(ValueError):p.validate(root,source,inventory,premises,*results,'success')
   with self.assertRaises(ValueError):p.validate(root,source,inventory,premises,'success','success','skipped')
   extra=root/'wrong/receipt.json';extra.parent.mkdir();extra.write_text(bv)
   with self.assertRaises(ValueError):valid()
 def test_fixed_workflow_and_serial_shape(self):
  repo=pathlib.Path(__file__).resolve().parents[3]
  serial=(repo/'scripts/native-sqlite-typed-package').read_text()
  self.assertNotIn('owned-bulk-insert',serial)
  workflow=(repo/'.github/workflows/native-sqlite-typed-package.yml').read_text()
  self.assertIn('needs: [measured-proof, version-delete, bulk-insert]',workflow)
  self.assertIn("github.head_ref == 'sqlite/native-typed-bulk-insert'",workflow)
  self.assertIn('steps: *sqlite_package_steps',workflow)
  self.assertIn("SQLITE_BULK_ACCEPTANCE: '1'",workflow)
if __name__=='__main__':unittest.main()
