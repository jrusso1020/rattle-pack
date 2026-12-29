"""Lean guard checks; no system service or native proof is launched."""
import importlib.util, json, pathlib, tempfile, unittest, subprocess, textwrap
from unittest.mock import patch
spec=importlib.util.spec_from_file_location('hosted_proof',pathlib.Path(__file__).with_name('hosted_proof.py'))
h=importlib.util.module_from_spec(spec);spec.loader.exec_module(h)
class Guard(unittest.TestCase):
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
if __name__=='__main__':unittest.main()
