"""Retire only a fully accepted independent scenario's disposable output base."""
import hashlib,json,os,pathlib,shutil,stat

def finish(root,output,client,report,expected,cache=None):
 root=pathlib.Path(root).resolve();output=pathlib.Path(output);client=pathlib.Path(client);report=pathlib.Path(report)
 if output.is_symlink() or output.parent.resolve()!=root or output.name!='bazel-output-main-'+expected['scenario']:raise ValueError('unexpected disposable output base')
 if output.resolve()==root or report.resolve().is_relative_to(output.resolve()):raise ValueError('report overlaps output base')
 if cache is not None:
  protected=pathlib.Path(cache).resolve()
  if output.resolve().is_relative_to(protected) or protected.is_relative_to(output.resolve()):raise ValueError('cache overlaps output base')
 if json.loads((report/'receipt.json').read_text())!=expected:raise ValueError('unverified scenario receipt')
 binary=client/'bazel-bin'
 if not binary.resolve().is_relative_to(output.resolve()):raise ValueError('consumer artifacts outside owned output base')
 files={p.name:p for p in binary.glob('consumer*') if p.is_file() and (p.name in ['consumer','consumer.verdict','consumer.verdict.axioms'] or p.name.endswith(('.theorem','.typing','.contracts','.so','.dylib')))}
 required=['consumer','consumer.crate.theorem','consumer.crate.typing','consumer.crate.contracts','consumer.verdict','consumer.verdict.axioms']
 if any(name not in files for name in required):raise ValueError('missing accepted proof/runtime artifact')
 closure=json.loads((report/'validated-closure.json').read_text())
 reachable=closure['reachable_outputs'];dependency_files={}
 for package in ['pack_model','pack_db','pack_mysql_native']:
  for suffix in ['contracts','theorem','typing','tests.theorem']:
   matches=[name for name in reachable if name.endswith('/'+package+'.'+suffix)]
   if not matches:raise ValueError('missing reachable dependency proof artifact')
   for name in matches:
    relative=pathlib.Path(name)
    if relative.is_absolute() or '..' in relative.parts or not name.startswith('bazel-out/'):raise ValueError('invalid dependency artifact path')
    artifact=client/relative
    if not artifact.resolve().is_relative_to(output.resolve()):raise ValueError('dependency artifact outside owned output base')
    dependency_files[name]=artifact
 def fingerprint(path,allow_empty=False):
  with path.open('rb') as stream:
   before=os.fstat(stream.fileno());digest=hashlib.file_digest(stream,'sha256').hexdigest();after=os.fstat(stream.fileno())
  if (before.st_size<=0 and not allow_empty) or (before.st_size,before.st_mtime_ns)!=(after.st_size,after.st_mtime_ns):raise ValueError('empty or changing accepted artifact')
  return {'sha256':digest,'size':before.st_size}
 tests_outputs={name for name in reachable if name.endswith('.tests.theorem')}
 def empty_tests(path):
  return path.name.endswith('.tests.theorem') and any((client/name).resolve()==path.resolve() for name in tests_outputs)
 manifest={name:fingerprint(path,empty_tests(path)) for name,path in sorted(files.items())}
 dependencies={name:fingerprint(path,name.endswith('.tests.theorem')) for name,path in sorted(dependency_files.items())}
 destination=report/'accepted-artifacts';destination.mkdir(exist_ok=True)
 # Retain actual verdict evidence; large theorem/contracts/typing/runtime outputs
 # are represented by streamed content identities after the successful build/run.
 for name in ['consumer.verdict','consumer.verdict.axioms']:
  target=destination/name;shutil.copy2(files[name],target,follow_symlinks=True)
  if fingerprint(target)!=manifest[name]:raise ValueError('accepted verdict copy differs')
  with target.open('rb') as copied:os.fsync(copied.fileno())
 evidence=destination/'manifest.json';evidence.write_text(json.dumps({'scenario':expected['scenario'],'files':manifest,'dependency_proofs':dependencies},sort_keys=True,indent=2))
 for path in [evidence,report/'receipt.json']:
  with path.open('rb') as stream:os.fsync(stream.fileno())
 directory=os.open(destination,os.O_RDONLY)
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
