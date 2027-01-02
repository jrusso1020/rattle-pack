"""One-shot hard-cgroup supervisor. Unsupported hosts fail closed.

Standalone 24 GiB swap is a bounded resource proposal, not evidence the theorem fits.
The workflow refuses allocation without 24 GiB disk plus 6 GiB reserve;
effective RAM/swap and ancestor headroom are checked before compiler launch.
The original complete theorem and 12 GiB RAM/3900s budget are unchanged.
"""
import json, os, pathlib, pwd, subprocess, sys, time, signal, hashlib
GIB = 1024**3
MEMORY, DEADLINE = 12*GIB, 3900

def swap_allowance(mode):
    # Existing package mode retains its original fixed policy; no arbitrary caps.
    return (16 if mode == '1' else 24)*GIB

SWAP = swap_allowance(os.environ.get('SQLITE_PACKAGE_ACCEPTANCE', ''))
CGROOT = pathlib.Path('/sys/fs/cgroup')

def number(path):
    value = path.read_text().strip()
    return None if value == 'max' else int(value)

def snapshot(group):
    names = ('memory.oom.group', 'memory.current', 'memory.peak', 'memory.max', 'memory.swap.current',
             'memory.swap.peak', 'memory.swap.max', 'memory.events', 'memory.events.local')
    return {n: (group/n).read_text().strip() for n in names if (group/n).exists()}

def check_headroom(group, root=CGROOT, info=None):
    group.relative_to(root)
    if info is None:
        info = {s.split(':')[0]: int(s.split()[1])*1024 for s in pathlib.Path('/proc/meminfo').read_text().splitlines() if s.startswith(('MemAvailable:', 'SwapFree:'))}
    if info['MemAvailable'] < MEMORY+GIB or info['SwapFree'] < SWAP:
        raise RuntimeError('insufficient available host RAM/swap headroom')
    for parent in [group, *group.parents]:
        if parent == root.parent: break
        for limit, current, required in [('memory.max','memory.current',MEMORY), ('memory.swap.max','memory.swap.current',SWAP)]:
            if parent == root and not (parent/limit).exists(): continue
            cap, used = number(parent/limit), number(parent/current)
            need = required-used if parent == group else required+(GIB if limit=='memory.max' else 0)
            if cap is not None and cap-used < need:
                raise RuntimeError('insufficient effective ancestor headroom: '+str(parent/limit))

def command(unit, report, repo, rattle, work):
    if os.getuid() == 0: raise RuntimeError('compiler must run as nonroot runner user')
    return ['sudo','-n','systemd-run','--no-ask-password','--wait','--pipe','--unit='+unit,
            '--uid='+pwd.getpwuid(os.getuid()).pw_name,'--gid='+str(os.getgid()),
            '--working-directory='+str(repo),'--property=MemoryAccounting=yes',
            '--property=MemoryMax=12G',f'--property=MemorySwapMax={SWAP//GIB}G',
            '--property=RuntimeMaxSec=3900','--property=KillMode=control-group','--property=OOMPolicy=kill','--property=TimeoutStopSec=10',
            '--setenv=RATTLE_HOME='+str(rattle),'--setenv=TMPDIR='+str(work),
            '--setenv=SQLITE_PACKAGE_ACCEPTANCE='+os.environ.get('SQLITE_PACKAGE_ACCEPTANCE',''),
            '--setenv=SQLITE_TYPED_PACKAGE_ACCEPTANCE='+os.environ.get('SQLITE_TYPED_PACKAGE_ACCEPTANCE',''),
            '--setenv=SQLITE_VERSION_DELETE_ACCEPTANCE='+os.environ.get('SQLITE_VERSION_DELETE_ACCEPTANCE',''),
            '--setenv=SQLITE_BULK_ACCEPTANCE='+os.environ.get('SQLITE_BULK_ACCEPTANCE',''),
            '--setenv=BAZEL_DISK_CACHE='+os.environ.get('BAZEL_DISK_CACHE',''), '--setenv=SQLITE_REQUIRE_MAIN_SEED='+os.environ.get('SQLITE_REQUIRE_MAIN_SEED',''),
            '--setenv=BAZEL='+os.environ.get('BAZEL',''), '--setenv=RATTLE='+os.environ.get('RATTLE',''),
            '--setenv=PYTHONUNBUFFERED=1','--setenv=PATH=/usr/local/bin:/usr/bin:/bin',
            sys.executable,str(pathlib.Path(__file__).resolve()),'inside',str(report)]

DRIVER_SCOPE = 'private explicit raw SQLite driver; no public model capability'
DRIVER_PREMISES = sorted(['sqlite_blob_driver::boundary::'+name for name in ('ps_open','ps_close','ps_prepare','ps_bind','ps_step','ps_copy','ps_finalize','ps_shape')]+['sqlite_blob_driver::blob_boundary::'+name for name in ('ps_bind_blob','ps_copy_blob')])

def source_revision(repo):
    return subprocess.check_output(['git','rev-parse','HEAD','HEAD^{tree}'],cwd=repo,text=True).splitlines()

def driver_inputs(repo):
    folder=repo/'native/sqlite/blob-driver'
    inputs=json.loads((folder/'inputs.json').read_text())
    expected={'main.rs','blob_driver.rs','blob_boundary.rt','blob_shim.c','proofs/Lib.antt','../adapter/boundary.rt','../adapter/shim.c','run.py'}
    if set(inputs)!=expected:raise RuntimeError('private driver input scope mismatch')
    for name,digest in inputs.items():
        if hashlib.sha256((folder/name).read_bytes()).hexdigest()!=digest:raise RuntimeError('private driver input digest mismatch')
    return inputs

def validate_driver_receipt(value,source,inputs):
    expected={'schema':1,'status':'passed','source':source,'inputs':inputs,'premises':DRIVER_PREMISES,'checks':{'theorem':True,'typing':True,'conditional_verdict':True,'runtime':True},'scope':DRIVER_SCOPE}
    if value!=expected:raise RuntimeError('incomplete or stale private driver proof receipt')

def run_driver_acceptance(report):
    repo=pathlib.Path(__file__).resolve().parents[3]
    destination=report/'blob-driver'
    if destination.exists():raise RuntimeError('fresh private driver report required')
    inputs=driver_inputs(repo);source=source_revision(repo)
    result=subprocess.run([sys.executable,'native/sqlite/blob-driver/run.py','--full-proof'],env={**os.environ,'SQLITE_BLOB_DRIVER_REPORT':str(destination)})
    if result.returncode:return result.returncode
    if driver_inputs(repo)!=inputs or source_revision(repo)!=source:raise RuntimeError('private driver proof inputs changed')
    validate_driver_receipt(json.loads((destination/'receipt.json').read_text()),source,inputs)
    return 0

def validate_typed_receipt(value,source,inventory,premises):
    expected={'schema':1,'status':'passed','source':source,'inventory':inventory,'premises':premises,'checks':['analysis','authenticated_model_cache','conditional_build','exact_premises','create','verify','physical_storage','typed_model_read','missing_duplicate_wrong_storage','typed_binary_update','physical_update_admission','typed_single_connection_transaction','single_parent_association_zero_multi_null_scope_order_reopen','batched_children_group_order_null_scope_empty_duplicate_bound_reopen','typed_inner_left_join_bound_scope_order_nullable_unmatched_reopen','unranked_preload_parent_groups_scope_null_order_empty_reopen','two_level_unranked_preload_frontiers_scope_null_order_empty_reopen','sqlite_ranked_per_parent_top_one_ties_scope_empty_bounds_reopen','ranked_per_parent_top_one_window_ties_scope_empty_bounds_reopen','independent_generic_nested_create_atomic_rollback_reopen','nested_owned_existing_update_new_child_noop_missing_moved_owner_late_duplicate_rollback_reopen','nested_scoped_delete_owned_missing_wrong_owner_late_failure_rollback_reopen','same_connection_savepoint_duplicate_recovery_nested_rollback_reopen']}
    if value!=expected:raise RuntimeError('missing, stale or incomplete typed package receipt')

NESTED_PREMISES=sorted('pack_sqlite::boundary::'+name for name in ['ps_open','ps_close','ps_prepare','ps_bind','ps_step','ps_copy','ps_shape','ps_finalize','ps_script','ps_in_transaction'])
def validate_nested_receipt(value,source,inventory):
    expected={'schema':1,'status':'passed','source':source,'inventory':inventory,'premises':NESTED_PREMISES,'checks':['analysis','authenticated_model_cache','conditional_build','actual_ten_premises','create','verify','physical_ownership_rollback_reopen','nested_owned_existing_update_new_child_noop_missing_moved_owner_late_duplicate_rollback_reopen','nested_scoped_delete_owned_missing_wrong_owner_late_failure_rollback_reopen'],'scope':'independent generic nested-create consumer'}
    if value!=expected:raise RuntimeError('missing, stale or incomplete nested-create receipt')

def validate_savepoint_receipt(value,source,inventory):
    expected={'schema':1,'status':'passed','source':source,'inventory':inventory,'premises':NESTED_PREMISES,'checks':['analysis','authenticated_model_cache','conditional_build','actual_ten_premises','create','verify','physical_durable_commit_rollback_reopen','same_connection_savepoint_duplicate_recovery_nested_rollback_reopen'],'scope':'independent savepoint recovery consumer'}
    if value!=expected:raise RuntimeError('missing, stale or incomplete savepoint receipt')

def validate_version_delete_receipt(value,source,inventory):
    expected={'schema':1,'status':'passed','source':source,'inventory':inventory,'premises':NESTED_PREMISES,'checks':['analysis','authenticated_model_cache','conditional_build','actual_ten_premises','create','verify','physical_compare_only_delete_rollback_reopen','owned_version_delete_both_orders_stale_wrong_owner_missing_MAX_late_failure_reopen'],'scope':'independent owned version-delete consumer'}
    if value!=expected:raise RuntimeError('missing, stale or incomplete version-delete receipt')

BULK_PREMISES=sorted(NESTED_PREMISES+['pack_sqlite::adapter::bulk_boundary::ps_changes'])
def validate_bulk_receipt(value,source,inventory):
    expected={'schema':1,'status':'passed','source':source,'inventory':inventory,'premises':BULK_PREMISES,'checks':['analysis','authenticated_model_cache','conditional_build','actual_eleven_premises','create','verify','physical_multirow_count_atomic_rollback_reopen','plain_multirow_insert_chunk_counts_null_middle_last_rollback_reopen'],'scope':'independent plain bulk-insert consumer'}
    if value!=expected:raise RuntimeError('missing, stale or incomplete bulk receipt')

def inside(report):
    (report/'ready').write_text('waiting for verified hard caps\n')
    deadline = time.monotonic()+45
    while not (report/'permit').exists():
        if time.monotonic()>deadline: raise RuntimeError('preflight gate timed out')
        time.sleep(.1)
    command = [sys.executable,'scripts/native-sqlite-package'] if os.environ.get('SQLITE_PACKAGE_ACCEPTANCE') == '1' else [sys.executable,'native/sqlite/adapter/run.py']
    typed = os.environ.get('SQLITE_TYPED_PACKAGE_ACCEPTANCE', '')
    version_delete=os.environ.get('SQLITE_VERSION_DELETE_ACCEPTANCE','')
    bulk=os.environ.get('SQLITE_BULK_ACCEPTANCE','')
    if bulk not in ('','1') or (bulk=='1' and (typed or version_delete)):raise RuntimeError('invalid fixed bulk package mode')
    if version_delete not in ('','1') or (version_delete=='1' and typed):raise RuntimeError('invalid fixed version-delete package mode')
    if typed not in ('', '1'): raise RuntimeError('invalid typed package mode')
    if typed == '1':
        if os.environ.get('SQLITE_PACKAGE_ACCEPTANCE') != '1': raise RuntimeError('typed package requires package bounds')
        if (report/'typed-receipt.json').exists(): raise RuntimeError('fresh typed receipt required')
        command = [sys.executable, 'scripts/native-sqlite-typed-package']
    if version_delete=='1':
        if os.environ.get('SQLITE_PACKAGE_ACCEPTANCE')!='1':raise RuntimeError('version-delete requires package bounds')
        if (report/'receipt.json').exists():raise RuntimeError('fresh version-delete receipt required')
        command=[sys.executable,'scripts/native-sqlite-version-delete-package']
    if bulk=='1':
        if os.environ.get('SQLITE_PACKAGE_ACCEPTANCE')!='1':raise RuntimeError('bulk requires package bounds')
        if (report/'receipt.json').exists():raise RuntimeError('fresh bulk receipt required')
        command=[sys.executable,'scripts/native-sqlite-bulk-package']
    result = subprocess.run(command)
    code=result.returncode
    if typed=='1' and code==0:
        repo=pathlib.Path(__file__).resolve().parents[3]
        names=subprocess.check_output(['git','ls-files','-z'],cwd=repo).decode().split('\0')
        inventory={n:hashlib.sha256((repo/n).read_bytes()).hexdigest() for n in names if n}
        premises=json.loads((repo/'examples/native-sqlite-typed-consumer/premises.json').read_text())
        validate_nested_receipt(json.loads((report/'nested-create/receipt.json').read_text()),source_revision(repo),inventory)
        validate_savepoint_receipt(json.loads((report/'savepoint-recovery/receipt.json').read_text()),source_revision(repo),inventory)
        validate_typed_receipt(json.loads((report/'typed-receipt.json').read_text()),source_revision(repo),inventory,premises)
    if bulk=='1' and code==0:
        repo=pathlib.Path(__file__).resolve().parents[3]
        names=subprocess.check_output(['git','ls-files','-z'],cwd=repo).decode().split('\0')
        inventory={n:hashlib.sha256((repo/n).read_bytes()).hexdigest() for n in names if n}
        validate_bulk_receipt(json.loads((report/'receipt.json').read_text()),source_revision(repo),inventory)
    if version_delete=='1' and code==0:
        repo=pathlib.Path(__file__).resolve().parents[3]
        names=subprocess.check_output(['git','ls-files','-z'],cwd=repo).decode().split('\0')
        inventory={n:hashlib.sha256((repo/n).read_bytes()).hexdigest() for n in names if n}
        validate_version_delete_receipt(json.loads((report/'receipt.json').read_text()),source_revision(repo),inventory)
    if os.environ.get('SQLITE_PACKAGE_ACCEPTANCE')!='1':
        (report/'adapter-result.json').write_text(json.dumps({'returncode':code}))
        if code==0:code=run_driver_acceptance(report)
    (report/'compiler-result.json').write_text(json.dumps({'returncode':code}))
    raise SystemExit(code)

def supervise(report, repo, rattle, work, unit):
    if not (CGROOT/'cgroup.controllers').exists() or not pathlib.Path('/run/systemd/system').exists():
        raise RuntimeError('unified cgroup/systemd required; no unbounded fallback')
    if any((report/n).exists() for n in ('ready','permit','compiler-result.json')):
        raise RuntimeError('report directory must be fresh')
    report.mkdir(parents=True,exist_ok=True)
    cmd=command(unit,report,repo,rattle,work)
    (report/'invocation.json').write_text(json.dumps(cmd,indent=2))
    process=None; group=None; started=time.monotonic(); oom=False
    try:
        with (report/'compiler.log').open('w') as log:
            process=subprocess.Popen(cmd,stdout=log,stderr=subprocess.STDOUT)
            while not (report/'ready').exists():
                if process.poll() is not None or time.monotonic()-started>35: raise RuntimeError('bounded service startup failed')
                time.sleep(.1)
            relative=subprocess.check_output(['sudo','-n','systemctl','show',unit,'--property=ControlGroup','--value'],text=True).strip()
            if not relative.startswith('/') or '..' in pathlib.PurePosixPath(relative).parts: raise RuntimeError('invalid cgroup')
            group=CGROOT/relative.lstrip('/')
            if number(group/'memory.max')!=MEMORY or number(group/'memory.swap.max')!=SWAP: raise RuntimeError('hard caps not applied')
            properties=subprocess.check_output(['sudo','-n','systemctl','show',unit,'--property=RuntimeMaxUSec,KillMode,User,OOMPolicy,TimeoutStopUSec'],text=True)
            actual=dict(line.split('=',1) for line in properties.splitlines() if '=' in line)
            expected={'RuntimeMaxUSec':'1h 5min','KillMode':'control-group','User':pwd.getpwuid(os.getuid()).pw_name,'OOMPolicy':'kill','TimeoutStopUSec':'10s'}
            if any(actual.get(k)!=v for k,v in expected.items()): raise RuntimeError('service safety properties not applied: '+properties)
            (report/'service-properties.txt').write_text(properties)
            if number(group/'memory.oom.group') != 1: raise RuntimeError('kernel group OOM kill not enabled')
            check_headroom(group, CGROOT)
            (report/'preflight.json').write_text(json.dumps({'cgroup':relative,'limits':snapshot(group)},indent=2))
            (report/'permit').write_text('hard caps and ancestor headroom checked\n')
            with (report/'cgroup-samples.jsonl').open('w') as samples:
                while True:
                    if group.exists():
                        sample=snapshot(group)
                        events=dict(line.split() for line in sample.get('memory.events','').splitlines())
                        oom=oom or any(int(events.get(key,0)) for key in ('oom','oom_kill','oom_group_kill'))
                        samples.write(json.dumps({'seconds':time.monotonic()-started,**sample})+'\n'); samples.flush()
                    if process.poll() is not None: break
                    if time.monotonic()-started>DEADLINE+60: raise RuntimeError('outer supervisor deadline exceeded')
                    time.sleep(.25)
            result=report/'compiler-result.json'
            if oom or process.returncode or not result.exists() or json.loads(result.read_text())['returncode']!=0:
                raise RuntimeError('full conditional verification failed or incomplete (including OOM)')
    finally:
        if process is not None:
            result=subprocess.run(['sudo','-n','systemctl','show',unit,'--property=Result,ExecMainStatus,ExecMainCode,MemoryPeak,MemorySwapPeak,ControlGroup'],capture_output=True,text=True)
            (report/'systemd-result.txt').write_text(result.stdout+result.stderr)
            subprocess.run(['sudo','-n','systemctl','stop',unit],check=False)
            if process.poll() is None:
                try: process.wait(timeout=15)
                except subprocess.TimeoutExpired: process.kill(); process.wait()
            subprocess.run(['sudo','-n','systemctl','reset-failed',unit],check=False)

if __name__=='__main__':
    if sys.argv[1:2]==['inside']: inside(pathlib.Path(sys.argv[2]))
    elif len(sys.argv)==6:
        def cancelled(signum, frame): raise RuntimeError('supervisor cancelled: '+str(signum))
        signal.signal(signal.SIGTERM,cancelled); signal.signal(signal.SIGINT,cancelled)
        supervise(*map(pathlib.Path,sys.argv[1:5]),sys.argv[5])
    else: raise SystemExit('usage: hosted_proof.py REPORT REPO RATTLE WORK UNIT')
