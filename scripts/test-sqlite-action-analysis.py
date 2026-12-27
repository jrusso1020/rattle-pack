"""Command/provenance safety checks; no Bazel invocation."""
import importlib.util,pathlib
spec=importlib.util.spec_from_file_location('analysis',pathlib.Path(__file__).with_name('sqlite-action-analysis.py'));m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m)
m.validate(m.BRANCH,m.BASE)
for branch,base in [('main',m.BASE),(m.BRANCH,'0'*40)]:
 try:m.validate(branch,base)
 except ValueError:pass
 else:raise AssertionError('unreviewed provenance accepted')
for verb in ['build','test','run','aquery; build']:
 try:m.command('bazel',verb,'//ci:model-tests','/rattle')
 except ValueError:pass
 else:raise AssertionError('proof command accepted')
cmd=m.command('bazel','aquery','@rattle_pack//ci:model-tests','/rattle','/pack')
assert cmd[1]=='aquery' and '--override_module=rattle_pack=/pack' in cmd
assert len(m.actions({'actions':[{'mnemonic':'RattleTheorem'},{'mnemonic':'CppCompile'}]}))==1
print('PASS branch/base invalidation, proof-command rejection, external override and selector stubs')

from unittest.mock import patch
import subprocess
with patch.object(m.subprocess,'run',side_effect=subprocess.CalledProcessError(1,['git','diff'])) as guard:
 try:m.source_guard(pathlib.Path('/repo'))
 except subprocess.CalledProcessError:pass
 else:raise AssertionError('changed source accepted')
 args=guard.call_args.args[0]
 assert args[:4]==['git','diff','--exit-code',m.BASE]
 assert sum(x.startswith(':(exclude)') for x in args)==4
print('PASS changed-source guard fails before aquery; exact four diagnostic exclusions')
