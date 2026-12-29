"""Cheap provisional package wiring check, not Bazel analysis or proof."""
import pathlib,re,subprocess
repo=pathlib.Path(__file__).resolve().parents[2]
package=repo/'native/sqlite';consumer=repo/'examples/native-package-consumer'
b=(package/'BUILD.bazel').read_text();root=(package/'lib.rs').read_text()
for name in ['adapter.rs','driver.rs','boundary.rt']:
 assert (package/'adapter'/name).is_file()
 assert '$(location adapter/'+name+')' in b
 assert '$(location generated/'+name+')' in b
assert '#[path' not in root
assert 'pub use adapter::{Sqlite, SqliteSession};' in root
for dependency in ['pack_db','pack_model']:assert 'use '+dependency+';' in root
build=(consumer/'BUILD.bazel').read_text()
expected=['ps_open','ps_close','ps_prepare','ps_bind','ps_step','ps_copy','ps_finalize','ps_shape','ps_script','ps_in_transaction','ps_bind_blob','ps_copy_blob']
assert re.findall(r'"(ps_\w+)"',build)==expected
assert 'proved = False' not in build
subprocess.run(['python3',str(package/'adapter/verify_inputs.py')],cwd=repo,check=True)
print('PASS provisional source wiring and exact twelve contracts; NO Bazel/proof verdict')
