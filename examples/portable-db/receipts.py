"""Exact-source runtime receipts, independent of native proof results."""
import hashlib, json, pathlib, subprocess
ENGINES = ('sqlite', 'pg', 'mysql')
COVERAGE = ['plain-bulk-insert-count17-four-chunks-null-middle-last-rollback-reopen','owned-version-delete-compare-only-both-orders-stale-owner-wrong-owner-missing-max-late-failure-reopen','owned-optimistic-id-owner-version-noop-stale-wrong-owner-max-late-failure-reopen','same-connection-savepoint-duplicate-recovery-nested-rollback-reopen','nested-scoped-delete-owned-missing-wrong-owner-late-failure-rollback-reopen','generic-nested-create-owned-update-new-child-noop-missing-moved-owner-late-duplicate-rollback-reopen','ranked-pg-sqlite-mysql-top-one-window-ties-scope-reopen','two_level_unranked_preload_frontiers_scope_null_order_empty_reopen','unranked_preload_parent_groups_scope_null_order_empty_reopen','typed_inner_left_join_bound_scope_order_nullable_unmatched_reopen','batched_children_group_order_null_scope_empty_duplicate_bound_reopen','association-single-parent-zero-multi-null-scope-order-reopen','date-default', 'date-null', 'date-bounds', 'date-edit', 'date-rollback', 'date-reopen','decimal-exact-pair','decimal-default-null','decimal-bounds','decimal-edit-rollback','decimal-id-reopen','time-microsecond','time-default-null','time-bounds','time-edit-rollback','time-reopen']
def identity(root):
    def git(*args): return subprocess.check_output(['git', *args], cwd=root, text=True).strip()
    subprocess.run(['git','diff','--quiet','HEAD'],cwd=root,check=True)
    inventory={p:hashlib.sha256((root/p).read_bytes()).hexdigest() for p in git('ls-files').splitlines() if (root/p).is_file()}
    return {'head':git('rev-parse','HEAD'),'tree':git('rev-parse','HEAD^{tree}'),'inventory':inventory,'inventory_sha256':hashlib.sha256(json.dumps(inventory,sort_keys=True,separators=(',',':')).encode()).hexdigest()}
def validate(expected, reports):
    if set(reports)!=set(ENGINES): raise ValueError('missing or unexpected engine')
    for engine in ENGINES:
        if reports[engine] != {'source':expected,'engine':engine,'coverage':COVERAGE,'status':'passed'}: raise ValueError('stale or incomplete receipt: '+engine)
def main():
    import sys
    root=pathlib.Path(__file__).resolve().parents[2]
    expected=identity(root)
    out=pathlib.Path(sys.argv[1]);out.mkdir(parents=True,exist_ok=True)
    if '--verify' in sys.argv:
        saved=json.loads((out/'expected.json').read_text())
        if saved!=expected: raise ValueError('stale expected source')
        validate(saved,{e:json.loads((out/(e+'.json')).read_text()) for e in ENGINES})
    else: (out/'expected.json').write_text(json.dumps(expected,sort_keys=True)+'\n')
if __name__=='__main__': main()
