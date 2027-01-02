"""Retire only a fully accepted independent scenario's disposable output base."""
import hashlib,json,os,pathlib,shutil,stat
from phase_policy import PHASES,scenarios_for

def finish(root,output,client,report,expected,cache=None):
 root=pathlib.Path(root).resolve();output=pathlib.Path(output);client=pathlib.Path(client);report=pathlib.Path(report)
 owners=[phase for phase in PHASES if expected['scenario'] in scenarios_for(phase)]
 if len(owners)!=1:raise ValueError('scenario does not have one fixed shard')
 if output.is_symlink() or output.parent.resolve()!=root or output.name!='bazel-output-'+owners[0]+'-'+expected['scenario']:raise ValueError('unexpected disposable output base')
 if output.resolve()==root or report.resolve().is_relative_to(output.resolve()):raise ValueError('report overlaps output base')
 if cache is not None:
  protected=pathlib.Path(cache).resolve()
  if output.resolve().is_relative_to(protected) or protected.is_relative_to(output.resolve()):raise ValueError('cache overlaps output base')
 if json.loads((report/'receipt.json').read_text())!=expected:raise ValueError('unverified scenario receipt')
 def digest(path):
  with path.open('rb') as stream:return hashlib.file_digest(stream,'sha256').digest()
 for name in ['consumer.verdict','consumer.verdict.axioms']:
  archived=report/name
  if not archived.is_file() or archived.stat().st_size==0:raise ValueError('missing archived verdict evidence')
  built=client/'bazel-bin'/name
  if built.is_file():
   if not built.resolve().is_relative_to(output.resolve()):raise ValueError('built verdict outside owned output base')
   if digest(archived)!=digest(built):raise ValueError('archived verdict differs from built verdict')
  with archived.open('rb') as stream:os.fsync(stream.fileno())
 with (report/'receipt.json').open('rb') as stream:os.fsync(stream.fileno())
 directory=os.open(report,os.O_RDONLY)
 try:os.fsync(directory)
 finally:os.close(directory)
 def writable_directories(fd):
  info=os.fstat(fd)
  if info.st_uid!=os.geteuid():raise PermissionError('output directory not owned by cleanup user')
  os.fchmod(fd,stat.S_IMODE(info.st_mode)|0o700)
  for entry in os.scandir(fd):
   if entry.is_dir(follow_symlinks=False):
    child=os.open(entry.name,os.O_RDONLY|os.O_DIRECTORY|os.O_NOFOLLOW,dir_fd=fd)
    try:writable_directories(child)
    finally:os.close(child)
 owned=os.open(output,os.O_RDONLY|os.O_DIRECTORY|os.O_NOFOLLOW)
 try:writable_directories(owned)
 finally:os.close(owned)
 shutil.rmtree(output)
 if output.exists() or output.is_symlink():raise RuntimeError('completed output base was not removed')
