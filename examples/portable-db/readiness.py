"""Bounded checks of the actual SQL transport, not temporary socket servers."""
import subprocess, time

def wait_ready(command, seconds, *, run=subprocess.run, clock=time.monotonic, sleep=time.sleep):
    deadline=clock()+seconds
    detail='no SQL response'
    while True:
        remaining=deadline-clock()
        if remaining<=0: raise RuntimeError('SQL readiness deadline exceeded: '+detail)
        try:
            result=run(command,check=False,capture_output=True,text=True,timeout=min(3,remaining))
            if result.returncode==0: return
            detail=(result.stderr or result.stdout or 'nonzero SQL status')[-400:]
        except subprocess.TimeoutExpired:
            detail='SQL command timed out'
        remaining=deadline-clock()
        if remaining>0: sleep(min(.25,remaining))
