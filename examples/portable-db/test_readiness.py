"""SQL readiness succeeds only on a successful probe, with a real deadline."""
import subprocess, unittest
from readiness import wait_ready
class Clock:
    now=0
    def clock(self): return self.now
    def sleep(self, value): self.now+=value
class Readiness(unittest.TestCase):
    def test_transient_sql_failure_then_success(self):
        clock=Clock();calls=[]
        def run(command, **kwargs):
            calls.append((command,kwargs['timeout']))
            return subprocess.CompletedProcess(command,1 if len(calls)==1 else 0,'','starting')
        wait_ready(['sql-probe'],1,run=run,clock=clock.clock,sleep=clock.sleep)
        self.assertEqual(len(calls),2)
        self.assertTrue(all(0<t<=1 for _,t in calls))
    def test_failure_and_command_timeout_are_bounded(self):
        for timeout in (False,True):
            with self.subTest(timeout=timeout):
                clock=Clock();calls=[]
                def run(command, **kwargs):
                    calls.append(kwargs['timeout'])
                    if timeout:
                        clock.sleep(kwargs['timeout'])
                        raise subprocess.TimeoutExpired(command,kwargs['timeout'])
                    return subprocess.CompletedProcess(command,1,'','not ready')
                with self.assertRaisesRegex(RuntimeError,'SQL readiness deadline exceeded'):
                    wait_ready(['sql-probe'],1,run=run,clock=clock.clock,sleep=clock.sleep)
                self.assertLessEqual(clock.now,1)
                self.assertLessEqual(len(calls),4)
if __name__=='__main__': unittest.main()
