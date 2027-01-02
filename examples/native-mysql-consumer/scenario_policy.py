"""Exact independently proved main scenarios; never a combined-program verdict."""
import json,shutil
SCENARIOS=('crud','pages','history','association','join','nested_create','savepoint_recovery','owned_optimistic','owned_version_delete','bulk_insert')
COVERAGE={'bulk_insert':'plain-multirow/17rows-four-chunks/authoritative-count/NULL/middle-last-constraint-rollback/reopen','owned_version_delete':'id-owner-declared-version/compare-only/both-orders/stale-owner-conflict/wrong-owner-missing/missing/MAX/late-constraint-rollback/reopen','owned_optimistic':'id-owner-version/both-orders/positive/noop/stale-owner-conflict/wrong-owner-missing/missing/MAX/late-history-rollback/reopen','savepoint_recovery':'duplicate-recovery/durable-commit/fresh-read/nested-rollback/caught-poison/loss-probe/reopen','nested_create':'generic-nested-create/generated-parent-two-children/duplicate-second-rollback/protected-owner/invalid-cast/owned-existing-update/new-child/no-op/missing-child/moved-owner/late-duplicate-rollback/scoped-delete/owned-missing-wrong-owner/delete-late-failure-rollback/reopen','join':'inner/left/bound-on-before-where/order/nullable-child/unmatched/reopen','association':'ranked-mysql-top-one-window/ties/scope/empty/reopen/two-level-unranked/frontier-grouping/scope/null/order/empty/reopen/unranked-preload/parent-groups/scope/null/order/empty/batch/group-order/empty/duplicate/bound/no-io/single-parent/zero/multiple/nullable-owner/nullable-value/bound-scope/deterministic-order/reopen','crud':'CRUD/no-op/transaction-rollback/raw-COMMIT-rejection/duplicate-poison/reopen','pages':'bound-filter/deterministic-keyset-pages/reopen','history':'version-edit/history/stale/missing/MAX/append-failure/rollback/races/reopen'}
PREMISES=sorted('pack_mysql_native::boundary::'+n for n in ['mn_open','mn_close','mn_prepare','mn_bind','mn_execute','mn_scalar','mn_control','mn_rows','mn_insert_metadata'])
SAVEPOINT_PREMISE='pack_mysql_native::adapter::savepoint_boundary::mn_savepoint'
def premises_for(name):
 if name=='bulk_insert':return sorted(PREMISES+['pack_mysql_native::adapter::bulk_boundary::mn_execute_count','pack_mysql_native::adapter::bulk_boundary::mn_tx_active'])
 return sorted(PREMISES+[SAVEPOINT_PREMISE]) if name=="savepoint_recovery" else PREMISES
def receipt(name,source,inventory):
 if name not in SCENARIOS:raise ValueError('unexpected scenario')
 return {'scenario':name,'source':source,'inventory':inventory,'coverage':COVERAGE[name],'premises':premises_for(name),'modes':['create','verify'],'checks':['analysis','authenticated_model_cache','conditional_build','actual_expected_premises']+(['savepoint_engine_active_duplicate_autoend_kill_no_reconnect'] if name=='savepoint_recovery' else ['transaction_held_mdl_engine_trigger_admission','real_myisam_trigger_rejection_no_side_effects','metadata_lock_concurrent_ddl'] if name=='bulk_insert' else []),'status':'passed'}
def validate_all(root,source,inventory):
 paths=list(root.rglob('receipt.json'))
 expected={root/name/'receipt.json' for name in SCENARIOS}
 if len(paths)!=len(SCENARIOS) or set(paths)!=expected:raise ValueError('missing, duplicate or unexpected main scenario receipt')
 for name in SCENARIOS:
  if json.loads((root/name/'receipt.json').read_text())!=receipt(name,source,inventory):raise ValueError('stale or incomplete scenario: '+name)

def package(example,client,name):
 if name not in SCENARIOS:raise ValueError('unexpected scenario')
 if name in ('nested_create','savepoint_recovery','owned_optimistic','owned_version_delete','bulk_insert'):
  example=example.parent/({'savepoint_recovery':'native-savepoint-consumer','owned_optimistic':'native-owned-optimistic-consumer','owned_version_delete':'native-version-delete-consumer','bulk_insert':'native-mysql-bulk-consumer'}.get(name,'native-nested-consumer'))
  client.mkdir();(client/'src').mkdir()
  for source,dest in [('MODULE.bazel','MODULE.bazel'),('src/main.rs','src/main.rs'),('BUILD.bazel' if name=='bulk_insert' else 'BUILD.mysql','BUILD.bazel')]:shutil.copy2(example/source,client/dest)
  return
 if name in ('association','join'):
  example=example.parent/('native-association-consumer' if name=='association' else 'native-join-consumer')
  client.mkdir();(client/'src').mkdir()
  for source,dest in [('MODULE.bazel','MODULE.bazel'),('src/main.rs','src/main.rs'),('BUILD.bazel','BUILD.bazel')]:shutil.copy2(example/source,client/dest)
  return
 client.mkdir();(client/'src').mkdir()
 shutil.copy2(example/'MODULE.bazel',client/'MODULE.bazel')
 shutil.copy2(example/('src/'+name+'.rs'),client/'src/main.rs')
 shutil.copy2(example/('BUILD.'+name),client/'BUILD.bazel')

def validate_graph(name,closure):
 if name not in SCENARIOS:raise ValueError('unexpected scenario')
 present={helper for helper in ('ticket_pages','ticket_edits','association_children','association_joins','nested_create','savepoint_recovery','owned_optimistic','owned_version_delete','bulk_insert') if any((path=='examples/portable-db/src/'+helper+'.rs' or path.endswith('/examples/portable-db/src/'+helper+'.rs')) for path in closure['source_inputs'])}
 expected={'pages':{'ticket_pages'},'history':{'ticket_edits'},'crud':set(),'association':{'association_children'},'join':{'association_joins'},'nested_create':{'nested_create'},'savepoint_recovery':{'savepoint_recovery'},'owned_optimistic':{'owned_optimistic'},'owned_version_delete':{'owned_version_delete'},'bulk_insert':{'bulk_insert'}}[name]
 if present!=expected:raise ValueError('scenario source closure includes missing or unrelated helper')
