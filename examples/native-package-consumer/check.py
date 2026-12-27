"""One reproducible Linux package acceptance; never falls back to unproved."""
import pathlib,subprocess,tempfile
root=pathlib.Path(__file__).resolve().parent
# Requires configured pinned Rattle Bazel module/toolchain and SQLite development library.
subprocess.run(['bazel','build','--jobs=1','//:consumer'],cwd=root,check=True)
with tempfile.TemporaryDirectory(prefix='package-sqlite-') as d:
 for mode in ['create','verify']:
  subprocess.run([str(root/'bazel-bin/consumer'),str(pathlib.Path(d)/'db.sqlite'),mode],cwd=root,check=True)
print('PASS complete package conditional build and independent process persistence')
