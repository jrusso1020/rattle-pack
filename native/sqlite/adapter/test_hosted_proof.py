"""Lean guard checks; no system service or native proof is launched."""
import ast, shutil, importlib.util, json, pathlib, tempfile, unittest, subprocess, textwrap
from unittest.mock import patch
spec=importlib.util.spec_from_file_location('hosted_proof',pathlib.Path(__file__).with_name('hosted_proof.py'))
h=importlib.util.module_from_spec(spec);spec.loader.exec_module(h)
class Guard(unittest.TestCase):
    def test_fresh_typed_client_requires_archived_update_policy(self):
        root=pathlib.Path(__file__).resolve().parents[3]
        tree=ast.parse((root/'scripts/native-sqlite-typed-package').read_text())
        copies=[n for n in ast.walk(tree) if isinstance(n,ast.Expr) and isinstance(n.value,ast.Call) and isinstance(n.value.func,ast.Attribute) and isinstance(n.value.func.value,ast.Name) and n.value.func.value.id=='shutil' and n.value.func.attr in ('copytree','copy2') and n.value.args and isinstance(n.value.args[0],ast.BinOp) and isinstance(n.value.args[0].left,ast.Name) and n.value.args[0].left.id=='example']
        copies.sort(key=lambda n:n.lineno)
        self.assertEqual([n.value.args[0].right.value for n in copies],['src','BUILD.bazel','update_policy.py'])
        packaging=compile(ast.fix_missing_locations(ast.Module(body=copies,type_ignores=[])),'actual-client-packaging','exec')
        with tempfile.TemporaryDirectory() as directory:
            base=pathlib.Path(directory);example=base/'archived-vendor';example.mkdir();(example/'src').mkdir();(example/'src/main.rs').write_text('main');(example/'BUILD.bazel').write_text('build')
            policy=(root/'examples/native-sqlite-typed-consumer/update_policy.py').read_bytes();(example/'update_policy.py').write_bytes(policy)
            client=base/'fresh-client';client.mkdir();exec(packaging,{'example':example,'client':client,'shutil':shutil})
            self.assertEqual((client/'update_policy.py').read_bytes(),policy)
            (example/'update_policy.py').unlink();client=base/'missing-client';client.mkdir()
            with self.assertRaises(FileNotFoundError):exec(packaging,{'example':example,'client':client,'shutil':shutil})
            with self.assertRaises(RuntimeError):h.validate_typed_receipt(None,['head','tree'],{'policy':'hash'},['exact'])

    def test_typed_lane_keeps_existing_package_bounds_and_owner_scope(self):
        root=pathlib.Path(__file__).resolve().parents[3]
        workflow=(root/'.github/workflows/native-sqlite-typed-package.yml').read_text()
        self.assertIn("startsWith(github.head_ref, 'sqlite/native-typed-')",workflow)
        self.assertIn("SQLITE_PACKAGE_ACCEPTANCE: '1'",workflow)
        self.assertIn("SQLITE_TYPED_PACKAGE_ACCEPTANCE: '1'",workflow)
        self.assertIn('existing 16 GiB swap',workflow)
        self.assertIn('scripts/ci-model-cache restore',workflow)
        self.assertNotIn('SQLITE_TYPED_PACKAGE_ACCEPTANCE',(root/'.github/workflows/native-sqlite-package.yml').read_text())
        self.assertEqual(h.swap_allowance('1'),16*h.GIB)

    def test_typed_receipt_rejects_missing_stale_or_partial(self):
        good={'schema':1,'status':'passed','source':['head','tree'],'inventory':{'x':'hash'},'premises':['exact'],'checks':['analysis','authenticated_model_cache','conditional_build','exact_premises','create','verify','physical_storage','typed_model_read','missing_duplicate_wrong_storage','typed_binary_update','physical_update_admission','typed_single_connection_transaction','single_parent_association_zero_multi_null_scope_order_reopen','batched_children_group_order_null_scope_empty_duplicate_bound_reopen','typed_inner_left_join_bound_scope_order_nullable_unmatched_reopen','unranked_preload_parent_groups_scope_null_order_empty_reopen','two_level_unranked_preload_frontiers_scope_null_order_empty_reopen','sqlite_ranked_per_parent_top_one_ties_scope_empty_bounds_reopen','ranked_per_parent_top_one_window_ties_scope_empty_bounds_reopen','independent_generic_nested_create_atomic_rollback_reopen','nested_owned_existing_update_new_child_noop_missing_moved_owner_late_duplicate_rollback_reopen','nested_scoped_delete_owned_missing_wrong_owner_late_failure_rollback_reopen','same_connection_savepoint_duplicate_recovery_nested_rollback_reopen']}
        h.validate_typed_receipt(good,['head','tree'],{'x':'hash'},['exact'])
        for key,bad in [('source',['old','tree']),('inventory',{}),('premises',[]),('checks',['create']),('checks',good['checks'][:-1]),('status','diagnostic')]:
            candidate=dict(good);candidate[key]=bad
            with self.assertRaises(RuntimeError):h.validate_typed_receipt(candidate,['head','tree'],{'x':'hash'},['exact'])

    def test_private_driver_receipt_rejects_stale_or_incomplete(self):
        source=['head','tree'];inputs={'source':'digest'}
        good={'schema':1,'status':'passed','source':source,'inputs':inputs,'premises':h.DRIVER_PREMISES,'checks':{'theorem':True,'typing':True,'conditional_verdict':True,'runtime':True},'scope':h.DRIVER_SCOPE}
        h.validate_driver_receipt(good,source,inputs)
        for key,bad in [('source',['old','tree']),('inputs',{}),('premises',[]),('checks',{'runtime':True}),('status','diagnostic')]:
            value=dict(good);value[key]=bad
            with self.assertRaises(RuntimeError):h.validate_driver_receipt(value,source,inputs)

    def test_private_driver_missing_receipt_fails(self):
        with tempfile.TemporaryDirectory() as directory:
            report=pathlib.Path(directory)
            with patch.object(h,'driver_inputs',return_value={'source':'digest'}),patch.object(h,'source_revision',return_value=['head','tree']),patch.object(h.subprocess,'run') as run:
                run.return_value.returncode=0
                with self.assertRaises(FileNotFoundError):h.run_driver_acceptance(report)
                self.assertIn('--full-proof',run.call_args.args[0])
                self.assertEqual(run.call_args.kwargs['env']['SQLITE_BLOB_DRIVER_REPORT'],str(report/'blob-driver'))
            (report/'blob-driver').mkdir()
            with patch.object(h.subprocess,'run') as run:
                with self.assertRaises(RuntimeError):h.run_driver_acceptance(report)
                run.assert_not_called()

    def test_standalone_driver_follows_old_success_only(self):
        for package,old,driver,expected in [('',0,0,0),('',1,0,1),('',0,2,2),('1',0,2,0)]:
            with tempfile.TemporaryDirectory() as directory:
                report=pathlib.Path(directory);(report/'permit').touch()
                with patch.dict(h.os.environ,{'SQLITE_PACKAGE_ACCEPTANCE':package}),patch.object(h.subprocess,'run') as run,patch.object(h,'run_driver_acceptance',return_value=driver) as extra:
                    run.return_value.returncode=old
                    with self.assertRaises(SystemExit) as exit:h.inside(report)
                    self.assertEqual(exit.exception.code,expected)
                    command=run.call_args.args[0]
                    self.assertEqual(command[1],'scripts/native-sqlite-package' if package=='1' else 'native/sqlite/adapter/run.py')
                    self.assertEqual(extra.call_count,int(package!='1' and old==0))
                    self.assertEqual(json.loads((report/'compiler-result.json').read_text())['returncode'],expected)

    def test_fixed_package_policy(self):
        self.assertEqual(h.swap_allowance('1'),16*h.GIB)
        for mode in ('','0','999G'):
            self.assertEqual(h.swap_allowance(mode),24*h.GIB)
        with patch.object(h,'SWAP',h.swap_allowance('1')):
            with patch.object(h.os,'getuid',return_value=1000),patch.object(h.pwd,'getpwuid') as user:
                user.return_value.pw_name='runner'
                command=h.command('p',None,pathlib.Path('/repo'),pathlib.Path('/rattle'),pathlib.Path('/work'))
                self.assertIn('--property=MemorySwapMax=16G',command)
                self.assertNotIn('--property=MemorySwapMax=24G',command)
            self.test_ancestor_headroom_and_root_without_limits()

    def test_swap_disk_preflight_before_allocation(self):
        workflow=pathlib.Path(__file__).resolve().parents[3]/'.github/workflows/native-sqlite.yml'
        source=workflow.read_text().split('      - name: Reserve bounded 24 GiB swap allowance\n        run: |\n',1)[1].split('      - name:',1)[0]
        source=textwrap.dedent(source)
        self.assertIn('count=24576',source)
        self.assertIn('available <= 30 * 1024 * 1024 * 1024',source)
        # Scale the pure shell boundary to GiB for macOS's older 32-bit bash arithmetic.
        source=source.replace('30 * 1024 * 1024 * 1024','30')
        for available,allowed in [(30,False),(31,True)]:
            prefix='test() { return 0; }; df() { printf "Avail\\n'+str(available)+'\\n"; }; sudo() { echo ALLOCATION >&2; return 99; };\n'
            result=subprocess.run(['bash','-c',prefix+source],capture_output=True,text=True)
            self.assertNotEqual(result.returncode,0)
            self.assertEqual('ALLOCATION' in result.stderr,allowed)

    def test_nonroot_hard_invocation(self):
        with patch.object(h.os,'getuid',return_value=1000),patch.object(h.os,'getgid',return_value=1000),patch.object(h.pwd,'getpwuid') as user:
            user.return_value.pw_name='runner'
            c=h.command('proof.service',pathlib.Path('/report'),pathlib.Path('/repo'),pathlib.Path('/rattle'),pathlib.Path('/work'))
        for f in ['--wait','--pipe','--uid=runner','--gid=1000','--property=MemoryMax=12G','--property=MemorySwapMax=24G','--property=RuntimeMaxSec=3900','--property=KillMode=control-group','--property=OOMPolicy=kill','--property=TimeoutStopSec=10','--setenv=RATTLE_HOME=/rattle','--working-directory=/repo']:self.assertIn(f,c)
        self.assertNotIn('--collect',c)
        with patch.object(h.os,'getuid',return_value=0):
            with self.assertRaisesRegex(RuntimeError,'nonroot'):h.command('p',None,None,None,None)
    def test_ancestor_headroom_and_root_without_limits(self):
        with tempfile.TemporaryDirectory() as d:
            root=pathlib.Path(d);group=root/'slice'/'proof';group.mkdir(parents=True)
            for p in [group.parent,group]:
                for n,v in [('memory.max','max'),('memory.current','0'),('memory.swap.max','max'),('memory.swap.current','0')]: (p/n).write_text(v)
            (group/'memory.max').write_text(str(h.MEMORY));(group/'memory.swap.max').write_text(str(h.SWAP))
            info={'MemAvailable':16*h.GIB,'SwapFree':h.SWAP};h.check_headroom(group,root,info)
            if h.SWAP>16*h.GIB:
                with self.assertRaisesRegex(RuntimeError,'available'):
                    h.check_headroom(group,root,dict(info,SwapFree=16*h.GIB))
            (group.parent/'memory.max').write_text(str(h.MEMORY))
            with self.assertRaisesRegex(RuntimeError,'ancestor'):h.check_headroom(group,root,info)
            (group.parent/'memory.max').write_text('max')
            for key in info:
                bad=dict(info);bad[key]=0
                with self.assertRaisesRegex(RuntimeError,'available'):h.check_headroom(group,root,bad)
            (group.parent/'memory.max').unlink()
            with self.assertRaises(FileNotFoundError):h.check_headroom(group,root,info)
    def test_no_systemd_no_launch(self):
        with patch.object(h.pathlib.Path,'exists',return_value=False),patch.object(h.subprocess,'Popen') as launch:
            with self.assertRaisesRegex(RuntimeError,'no unbounded fallback'):h.supervise(None,None,None,None,None)
            launch.assert_not_called()
    def test_inner_failure_preserved(self):
        with tempfile.TemporaryDirectory() as d:
            report=pathlib.Path(d);(report/'permit').write_text('checked')
            with patch.object(h.subprocess,'run') as run:
                run.return_value.returncode=7
                with self.assertRaises(SystemExit) as raised:h.inside(report)
                self.assertEqual(raised.exception.code,7)
                self.assertEqual(json.loads((report/'compiler-result.json').read_text()),{'returncode':7})
                self.assertNotIn('--runtime-inputs-only',run.call_args.args[0])
    def test_mock_service_success_and_fail_closed_cleanup(self):
        for failure in (None, 'bad-group', 'oom', 'missing-result', 'bad-properties', 'nonzero', 'deadline'):
            with self.subTest(failure=failure),tempfile.TemporaryDirectory() as d:
                base=pathlib.Path(d);group=base/'proof';group.mkdir();report=base/'report'
                for name,value in [('memory.oom.group',0 if failure=='bad-group' else 1),('memory.max',h.MEMORY),('memory.swap.max',h.SWAP),('memory.events','oom 1' if failure=='oom' else 'oom 0')]: (group/name).write_text(str(value))
                class Process:
                    returncode=None if failure=='deadline' else 7 if failure=='nonzero' else 0
                    def poll(self):return self.returncode
                    def wait(self,timeout=None):self.returncode=-15;return self.returncode
                def launch(*args,**kwargs):
                    (report/'ready').write_text('ready')
                    if failure!='missing-result':(report/'compiler-result.json').write_text('{"returncode":0}')
                    return Process()
                exists=pathlib.Path.exists
                def supported(path):return True if str(path) in ('/run/systemd/system',str(base/'cgroup.controllers')) else exists(path)
                properties='RuntimeMaxUSec=1h 5min\nKillMode=control-group\nUser=runner\nOOMPolicy=kill\nTimeoutStopUSec=10s\n'
                if failure=='bad-properties':properties=properties.replace('control-group','process')
                with patch.object(h,'CGROOT',base),patch.object(h.pathlib.Path,'exists',supported),patch.object(h,'command',return_value=['mock']),patch.object(h.subprocess,'Popen',side_effect=launch),patch.object(h.subprocess,'check_output',side_effect=['/proof',properties]),patch.object(h,'check_headroom'),patch.object(h.pwd,'getpwuid') as user,patch.object(h.subprocess,'run') as cleanup,patch.object(h.time,'monotonic',side_effect=[0,4000,4001] if failure=='deadline' else [0]*10):
                    user.return_value.pw_name='runner';cleanup.return_value.stdout='Result=success';cleanup.return_value.stderr=''
                    if failure:
                        with self.assertRaises(RuntimeError):h.supervise(report,base,base,base,'proof.service')
                    else:h.supervise(report,base,base,base,'proof.service')
                    self.assertTrue(any(c.args[0][2:4]==['systemctl','stop'] for c in cleanup.call_args_list))
                    self.assertEqual((report/'permit').exists(),failure not in ('bad-properties','bad-group'))
    def test_nested_receipt_rejects_missing_stale_and_partial(self):
        good={'schema':1,'status':'passed','source':['head','tree'],'inventory':{'x':'hash'},'premises':h.NESTED_PREMISES,'checks':['analysis','authenticated_model_cache','conditional_build','actual_ten_premises','create','verify','physical_ownership_rollback_reopen','nested_owned_existing_update_new_child_noop_missing_moved_owner_late_duplicate_rollback_reopen','nested_scoped_delete_owned_missing_wrong_owner_late_failure_rollback_reopen'],'scope':'independent generic nested-create consumer'}
        h.validate_nested_receipt(good,['head','tree'],{'x':'hash'})
        with self.assertRaises(RuntimeError):h.validate_nested_receipt(None,['head','tree'],{'x':'hash'})
        for key,bad in [('source',['old','tree']),('inventory',{}),('premises',[]),('checks',good['checks'][:-1]),('status','diagnostic'),('scope','combined proof')]:
            value=dict(good);value[key]=bad
            with self.assertRaises(RuntimeError):h.validate_nested_receipt(value,['head','tree'],{'x':'hash'})
    def test_savepoint_receipt_rejects_missing_stale_and_partial(self):
        good={'schema':1,'status':'passed','source':['head','tree'],'inventory':{'x':'hash'},'premises':h.NESTED_PREMISES,'checks':['analysis','authenticated_model_cache','conditional_build','actual_ten_premises','create','verify','physical_durable_commit_rollback_reopen','same_connection_savepoint_duplicate_recovery_nested_rollback_reopen'],'scope':'independent savepoint recovery consumer'}
        h.validate_savepoint_receipt(good,['head','tree'],{'x':'hash'})
        with self.assertRaises(RuntimeError):h.validate_savepoint_receipt(None,['head','tree'],{'x':'hash'})
        for key,bad in [('source',['old','tree']),('inventory',{}),('premises',[]),('checks',good['checks'][:-1]),('status','diagnostic'),('scope','combined proof')]:
            value=dict(good);value[key]=bad
            with self.assertRaises(RuntimeError):h.validate_savepoint_receipt(value,['head','tree'],{'x':'hash'})

    def test_version_delete_receipt_rejects_missing_stale_and_partial(self):
        good={'schema':1,'status':'passed','source':['head','tree'],'inventory':{'x':'hash'},'premises':h.NESTED_PREMISES,'checks':['analysis','authenticated_model_cache','conditional_build','actual_ten_premises','create','verify','physical_compare_only_delete_rollback_reopen','owned_version_delete_both_orders_stale_wrong_owner_missing_MAX_late_failure_reopen'],'scope':'independent owned version-delete consumer'}
        h.validate_version_delete_receipt(good,['head','tree'],{'x':'hash'})
        with self.assertRaises(RuntimeError):h.validate_version_delete_receipt(None,['head','tree'],{'x':'hash'})
        for key,bad in [('source',['old','tree']),('inventory',{}),('premises',[]),('checks',good['checks'][:-1]),('status','diagnostic'),('scope','combined proof')]:
            value=dict(good);value[key]=bad
            with self.assertRaises(RuntimeError):h.validate_version_delete_receipt(value,['head','tree'],{'x':'hash'})

    def test_fixed_version_delete_mode_is_exclusive_and_bounded(self):
        for typed,version,package in [('1','1','1'),('','2','1'),('','1','')]:
            with tempfile.TemporaryDirectory() as d,patch.dict(h.os.environ,{'SQLITE_TYPED_PACKAGE_ACCEPTANCE':typed,'SQLITE_VERSION_DELETE_ACCEPTANCE':version,'SQLITE_PACKAGE_ACCEPTANCE':package}),patch.object(h.subprocess,'run') as run:
                report=pathlib.Path(d);(report/'permit').write_text('ok')
                with self.assertRaises(RuntimeError):h.inside(report)
                run.assert_not_called()
        with tempfile.TemporaryDirectory() as d,patch.dict(h.os.environ,{'SQLITE_TYPED_PACKAGE_ACCEPTANCE':'','SQLITE_VERSION_DELETE_ACCEPTANCE':'1','SQLITE_PACKAGE_ACCEPTANCE':'1'}),patch.object(h.subprocess,'run') as run:
            report=pathlib.Path(d);(report/'permit').write_text('ok');run.return_value.returncode=7
            with self.assertRaises(SystemExit) as result:h.inside(report)
            self.assertEqual(result.exception.code,7)
            self.assertEqual(run.call_args.args[0],[h.sys.executable,'scripts/native-sqlite-version-delete-package'])

    def test_bulk_receipt_rejects_missing_stale_and_partial(self):
        good={'schema':1,'status':'passed','source':['head','tree'],'inventory':{'x':'hash'},'premises':h.BULK_PREMISES,'checks':['analysis','authenticated_model_cache','conditional_build','actual_eleven_premises','create','verify','physical_multirow_count_atomic_rollback_reopen','plain_multirow_insert_chunk_counts_null_middle_last_rollback_reopen'],'scope':'independent plain bulk-insert consumer'}
        h.validate_bulk_receipt(good,['head','tree'],{'x':'hash'})
        with self.assertRaises(RuntimeError):h.validate_bulk_receipt(None,['head','tree'],{'x':'hash'})
        for key,bad in [('source',['old','tree']),('inventory',{}),('premises',[]),('checks',[]),('status','diagnostic')]:
            value=dict(good);value[key]=bad
            with self.assertRaises(RuntimeError):h.validate_bulk_receipt(value,['head','tree'],{'x':'hash'})

if __name__=='__main__':unittest.main()
