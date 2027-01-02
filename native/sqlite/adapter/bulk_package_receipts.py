"""Require three fixed parallel SQLite package jobs at exact source/inventory."""
import hashlib,json,pathlib,subprocess,sys
import hosted_proof as proof

def validate(root,source,inventory,premises,typed_result,bulk_result,version_result):
    if (typed_result,bulk_result,version_result)!=('success','success','success'):raise ValueError('all three fixed package jobs must succeed')
    expected={root/'typed/typed-receipt.json',root/'typed/nested-create/receipt.json',root/'typed/savepoint-recovery/receipt.json',root/'bulk-insert/receipt.json',root/'version-delete/receipt.json'}
    found={p for p in root.rglob('*receipt.json') if p.is_file()}
    if found!=expected:raise ValueError('missing, duplicate, misplaced or unexpected package receipt')
    def read(path):return json.loads(path.read_text())
    proof.validate_typed_receipt(read(root/'typed/typed-receipt.json'),source,inventory,premises)
    proof.validate_nested_receipt(read(root/'typed/nested-create/receipt.json'),source,inventory)
    proof.validate_savepoint_receipt(read(root/'typed/savepoint-recovery/receipt.json'),source,inventory)
    proof.validate_version_delete_receipt(read(root/'version-delete/receipt.json'),source,inventory)
    proof.validate_bulk_receipt(read(root/'bulk-insert/receipt.json'),source,inventory)

if __name__=='__main__':
    import os
    repo=pathlib.Path(__file__).resolve().parents[3];root=pathlib.Path(sys.argv[1])
    source=proof.source_revision(repo)
    names=subprocess.check_output(['git','ls-files','-z'],cwd=repo).decode().split('\0')
    inventory={n:hashlib.sha256((repo/n).read_bytes()).hexdigest() for n in names if n}
    premises=json.loads((repo/'examples/native-sqlite-typed-consumer/premises.json').read_text())
    validate(root,source,inventory,premises,os.environ['TYPED_RESULT'],os.environ['BULK_RESULT'],os.environ['VERSION_DELETE_RESULT'])
    (root.parent/'sqlite-package-aggregate.json').write_text(json.dumps({'status':'passed','source':source,'inventory':inventory,'jobs':['typed','version-delete','bulk-insert']},sort_keys=True))
