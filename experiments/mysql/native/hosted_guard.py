"""One-shot hard-cgroup supervisor. Unsupported hosts fail closed."""
import json, os, pathlib, pwd, subprocess, sys, time, signal
GIB = 1024**3
MEMORY, SWAP, DEADLINE = 12*GIB, 16*GIB, 3900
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
    if os.environ.get('MYSQL_TYPED_INSERT_ACCEPTANCE','') not in ('','1'):raise RuntimeError('fixed typed INSERT mode required')
    if os.environ.get('MYSQL_PROOF_PHASE') not in ('main','associations','nested','savepoint','owned','version_delete','bulk','driver','scalars','generated'):raise RuntimeError('fixed MYSQL_PROOF_PHASE required')
    if os.getuid() == 0: raise RuntimeError('compiler must run as nonroot runner user')
    return ['sudo','-n','systemd-run','--no-ask-password','--wait','--pipe','--unit='+unit,
            '--uid='+pwd.getpwuid(os.getuid()).pw_name,'--gid='+str(os.getgid()),
            '--working-directory='+str(repo),'--property=MemoryAccounting=yes',
            '--property=MemoryMax=12G','--property=MemorySwapMax=16G',
            '--property=RuntimeMaxSec=3900','--property=KillMode=control-group','--property=OOMPolicy=kill','--property=TimeoutStopSec=10',
            '--setenv=RATTLE_HOME='+str(rattle),'--setenv=TMPDIR='+str(work),
            '--setenv=MYSQL_PROOF_PHASE='+os.environ['MYSQL_PROOF_PHASE'],
            '--setenv=MYSQL_TYPED_INSERT_ACCEPTANCE='+os.environ.get('MYSQL_TYPED_INSERT_ACCEPTANCE',''),
            *(['--setenv='+name+'='+os.environ.get(name,'') for name in ('MYSQL_TYPED_TOOLCHAIN','MYSQL_TYPED_INCLUDE_DIR','MYSQL_TYPED_LIB_DIR')] if os.environ.get('MYSQL_TYPED_INSERT_ACCEPTANCE')=='1' and os.environ['MYSQL_PROOF_PHASE']=='driver' else []),
            '--setenv=MYSQL_TEST_PORT='+os.environ['MYSQL_TEST_PORT'],
            '--setenv=MYSQL_CONTAINER='+os.environ.get('MYSQL_CONTAINER',''),
            '--setenv=MYSQL_RAW_RATTLE_HOME='+os.environ.get('MYSQL_RAW_RATTLE_HOME',''),
            '--setenv=BAZEL_DISK_CACHE='+os.environ.get('BAZEL_DISK_CACHE',''),
            '--setenv=BAZEL='+os.environ.get('BAZEL',''), '--setenv=RATTLE='+os.environ.get('RATTLE',''),
            '--setenv=PYTHONUNBUFFERED=1','--setenv=PATH=/usr/local/bin:/usr/bin:/bin',
            sys.executable,str(pathlib.Path(__file__).resolve()),'inside',str(report)]

def inside(report):
    (report/'service-pid').write_text(str(os.getpid()))
    (report/'ready').write_text('waiting for verified hard caps\n')
    deadline = time.monotonic()+45
    while not (report/'permit').exists():
        if time.monotonic()>deadline: raise RuntimeError('preflight gate timed out')
        time.sleep(.1)
    command = [sys.executable,'examples/native-mysql-consumer/check.py']
    result = subprocess.run(command)
    (report/'compiler-result.json').write_text(json.dumps({'returncode':result.returncode}))
    raise SystemExit(result.returncode)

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
            import importlib.util
            spec=importlib.util.spec_from_file_location('containment',repo/'experiments/mysql/native/containment.py');containment=importlib.util.module_from_spec(spec);spec.loader.exec_module(containment)
            service_pid=int((report/'service-pid').read_text());known=set()
            containment.scan(service_pid,relative,known)
            (report/'permit').write_text('hard caps and ancestor headroom checked\n')
            with (report/'cgroup-samples.jsonl').open('w') as samples:
                while True:
                    if process.poll() is None:containment.scan(service_pid,relative,known)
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
