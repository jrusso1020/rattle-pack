"""Dedicated-service descendant visibility; process races skip only vanished PIDs."""
import pathlib

def scan(service_pid,group,known,proc=pathlib.Path('/proc')):
 def gone(path):
  try:path.stat()
  except (FileNotFoundError,ProcessLookupError):return True
  return False
 parents={}
 for path in proc.iterdir():
  if not path.name.isdigit():continue
  try:
   stat=(path/'stat').read_text();tail=stat[stat.rfind(')')+2:].split();parents[int(path.name)]=int(tail[1])
  except (FileNotFoundError,ProcessLookupError):
   if not gone(path):raise ValueError('live process stat visibility lost')
 if service_pid not in parents and service_pid not in known:raise ValueError('service PID unavailable before validation')
 selected=({service_pid} if service_pid in parents else set())|{p for p in known if p in parents}
 while True:
  more={p for p,parent in parents.items() if parent in selected}
  if more<=selected:break
  selected|=more
 for pid in selected:
  path=proc/str(pid)
  try:
   lines=(path/'cgroup').read_text().splitlines();groups=[s[3:] for s in lines if s.startswith('0::')]
   if len(groups)!=1 or not(groups[0]==group or groups[0].startswith(group.rstrip('/')+'/')):raise ValueError('live descendant escaped dedicated cgroup')
   (path/'cmdline').read_bytes()
  except (FileNotFoundError,ProcessLookupError):
   if not gone(path):raise ValueError('live descendant visibility lost')
 known.update(selected)
