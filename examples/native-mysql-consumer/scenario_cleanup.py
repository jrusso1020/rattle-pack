"""Retire only a fully accepted independent scenario's disposable output base."""
import hashlib,json,os,pathlib,shutil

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
 required=['consumer','consumer.crate.theorem','consumer.verdict','consumer.verdict.axioms']
 destination=report/'accepted-artifacts';destination.mkdir(exist_ok=True)
 for name in required:
  if not (binary/name).is_file():raise ValueError('missing accepted artifact: '+name)
 # Keep consumer outputs, including any emitted runtime image, outside the sandbox.
 for source in binary.glob('consumer*'):
  if source.is_file():
   target=destination/source.name;shutil.copy2(source,target,follow_symlinks=True)
   with target.open('rb') as copied:os.fsync(copied.fileno())
 for name in required:
  def digest(path):
   with path.open('rb') as stream:return hashlib.file_digest(stream,'sha256').digest()
  if digest(destination/name)!=digest(binary/name):raise ValueError('accepted artifact copy differs')
 with (report/'receipt.json').open('rb') as receipt:os.fsync(receipt.fileno())
 directory=os.open(destination,os.O_RDONLY)
 try:os.fsync(directory)
 finally:os.close(directory)
 shutil.rmtree(output)
