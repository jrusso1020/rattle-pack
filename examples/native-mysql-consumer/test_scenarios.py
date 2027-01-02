import ast,json,pathlib,tempfile,unittest
import scenario_policy as p
class Scenarios(unittest.TestCase):
 def test_exact_inventory_refuses_missing_duplicate_stale_unexpected(self):
  with tempfile.TemporaryDirectory() as d:
   root=pathlib.Path(d);source=['head','tree'];inventory={'src':'hash'}
   for name in p.SCENARIOS:
    path=root/name/'receipt.json';path.parent.mkdir();path.write_text(json.dumps(p.receipt(name,source,inventory)))
   p.validate_all(root,source,inventory)
   path=root/'pages/receipt.json';good=path.read_text();path.unlink()
   with self.assertRaises(ValueError):p.validate_all(root,source,inventory)
   path.write_text(good)
   for key,bad in [('source',['old','tree']),('inventory',{}),('premises',[]),('modes',['create']),('status','diagnostic'),('scenario','crud')]:
    value=json.loads(good);value[key]=bad;path.write_text(json.dumps(value))
    with self.assertRaises(ValueError):p.validate_all(root,source,inventory)
   path.write_text(good);extra=root/'duplicate/receipt.json';extra.parent.mkdir();extra.write_text(good)
   with self.assertRaises(ValueError):p.validate_all(root,source,inventory)
 def test_packaging_excludes_other_roots_and_refuses_missing_source(self):
  example=pathlib.Path(__file__).resolve().parent
  helpers={'crud':None,'pages':'ticket_pages','history':'ticket_edits','association':'association_children','join':'association_joins','nested_create':'nested_create','savepoint_recovery':'savepoint_recovery','owned_optimistic':'owned_optimistic','owned_version_delete':'owned_version_delete','bulk_insert':'bulk_insert'}
  with tempfile.TemporaryDirectory() as d:
   root=pathlib.Path(d)
   for name in p.SCENARIOS:
    client=root/name;p.package(example,client,name)
    self.assertEqual({str(f.relative_to(client)) for f in client.rglob('*') if f.is_file()},{'MODULE.bazel','BUILD.bazel','src/main.rs'})
    special={'association':'native-association-consumer','join':'native-join-consumer','nested_create':'native-nested-consumer','savepoint_recovery':'native-savepoint-consumer','owned_optimistic':'native-owned-optimistic-consumer','owned_version_delete':'native-version-delete-consumer','bulk_insert':'native-mysql-bulk-consumer'}
    source=(example.parent/special[name]/'src/main.rs') if name in special else (example/('src/'+name+'.rs'))
    self.assertEqual((client/'src/main.rs').read_bytes(),source.read_bytes())
    tree=ast.parse((client/'BUILD.bazel').read_text())
    calls=[n for n in tree.body if isinstance(n,ast.Expr) and isinstance(n.value,ast.Call)]
    gen=next(n.value for n in calls if isinstance(n.value.func,ast.Name) and n.value.func.id=='genrule')
    fields={k.arg:ast.literal_eval(k.value) for k in gen.keywords}
    expected=['src/main.rs']+(['@rattle_pack//examples/portable-db:src/'+helpers[name]+'.rs'] if helpers[name] else [])
    self.assertEqual(fields['srcs'],expected)
    self.assertEqual(fields['outs'],['generated/main.rs']+(['generated/'+helpers[name]+'.rs'] if helpers[name] else []))
    binary=next(n.value for n in calls if isinstance(n.value.func,ast.Name) and n.value.func.id=='rattle_binary')
    fields={k.arg:ast.literal_eval(k.value) for k in binary.keywords}
    self.assertEqual(sorted(fields['axioms']),p.premises_for(name))
    optin='@rattle_pack//experiments/mysql/native/savepoints:pack_mysql_native'
    self.assertEqual(optin in fields['deps'],name=='savepoint_recovery')
    self.assertEqual('@rattle_pack//experiments/mysql/native/bulk:pack_mysql_native' in fields['deps'],name=='bulk_insert')
   empty=root/'missing';empty.mkdir();(empty/'MODULE.bazel').write_text('module')
   with self.assertRaises(FileNotFoundError):p.package(empty,root/'rejected','crud')
 def test_configured_graph_excludes_other_helpers(self):
  for name,own in [('crud',None),('pages','ticket_pages'),('history','ticket_edits'),('association','association_children'),('join','association_joins'),('nested_create','nested_create'),('savepoint_recovery','savepoint_recovery'),('owned_optimistic','owned_optimistic'),('owned_version_delete','owned_version_delete'),('bulk_insert','bulk_insert')]:
   sources=[] if own is None else ['external/rattle_pack/examples/portable-db/src/'+own+'.rs']
   p.validate_graph(name,{'source_inputs':sources})
   if own:p.validate_graph(name,{'source_inputs':['examples/portable-db/src/'+own+'.rs']})
   other='ticket_edits' if own!='ticket_edits' else 'ticket_pages'
   with self.assertRaises(ValueError):p.validate_graph(name,{'source_inputs':sources+['external/rattle_pack/examples/portable-db/src/'+other+'.rs']})
   if own:
    with self.assertRaises(ValueError):p.validate_graph(name,{'source_inputs':[]})
 def test_scenario_packaging_is_fixed(self):
  with self.assertRaises(ValueError):p.receipt('all',[],{})
if __name__=='__main__':unittest.main()
