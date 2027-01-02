import subprocess,sys,tempfile,pathlib,json,copy,importlib.util,os
from unittest.mock import patch
from aggregate import validate
from phase_policy import PHASES,coverage_for,scenarios_for,receipt as phase_receipt
import scenario_policy
native=pathlib.Path(__file__).resolve().parents[2]/'experiments/mysql/native'
spec=importlib.util.spec_from_file_location('guard',native/'hosted_guard.py');guard=importlib.util.module_from_spec(spec);spec.loader.exec_module(guard)
workflow=(pathlib.Path(__file__).resolve().parents[2]/'.github/workflows/native-mysql.yml').read_text()
phase_lines=[line.strip() for line in workflow.splitlines() if line.strip().startswith('phase: [')]
assert len(phase_lines)==1
flow=phase_lines[0].split(':',1)[1].strip();assert flow.startswith('[') and flow.endswith(']')
assert tuple(value.strip() for value in flow[1:-1].split(','))==PHASES
assert len(PHASES)==10 and len(set(PHASES))==10
for bad in ('','all','unknown'):
    with patch.dict(os.environ,{'MYSQL_PROOF_PHASE':bad}):
        try:guard.command('',None,None,None,None);raise AssertionError('invalid phase admitted')
        except RuntimeError as error:assert 'fixed MYSQL_PROOF_PHASE' in str(error)
with tempfile.TemporaryDirectory() as directory:
    root=pathlib.Path(directory);source=['head','tree'];inventory={'source':'hash'}
    def phase_folder(phase):return root/('native-mysql-package-evidence-'+phase)/phase
    for phase in PHASES:
        folder=phase_folder(phase);folder.mkdir(parents=True)
        value=phase_receipt(phase,source,inventory)
        (folder/'receipt.json').write_text(json.dumps(value))
    for phase in PHASES:
        for name in scenarios_for(phase):
            folder=phase_folder(phase)/'scenarios'/name;folder.mkdir(parents=True)
            (folder/'receipt.json').write_text(json.dumps(scenario_policy.receipt(name,source,inventory)))
    names=[name for phase in PHASES for name in scenarios_for(phase)]
    assert len(names)==10 and len(set(names))==10 and set(names)==set(scenario_policy.SCENARIOS)
    raw_spec=importlib.util.spec_from_file_location('raw_gate',native.parent/'blob-driver/gate.py');raw=importlib.util.module_from_spec(raw_spec);raw_spec.loader.exec_module(raw)
    nested=phase_folder('driver')/'raw-blob/receipt.json';nested.parent.mkdir()
    raw_value={'status':'passed','source':source,'inventory':inventory,'premises':raw.PREMISES,'checks':raw.CHECKS}
    nested.write_text(json.dumps(raw_value))
    validate(root,source,inventory,'success')
    for first,second in [(phase_folder('main')/'scenarios/crud/receipt.json',phase_folder('associations')/'scenarios/association/receipt.json'),(phase_folder('scalars')/'receipt.json',phase_folder('generated')/'receipt.json')]:
        original_first=first.read_text();original_second=second.read_text()
        first.write_text(original_second);second.write_text(original_first)
        try:validate(root,source,inventory,'success');raise AssertionError('whole swapped receipts admitted')
        except ValueError:pass
        first.write_text(original_first);second.write_text(original_second)
        validate(root,source,inventory,'success')
    correct=phase_folder('scalars')/'receipt.json';wrong=correct.parent.parent/'wrong-directory/receipt.json';wrong.parent.mkdir();correct.rename(wrong)
    try:validate(root,source,inventory,'success');raise AssertionError('valid receipt at wrong phase path admitted')
    except ValueError:pass
    wrong.rename(correct);validate(root,source,inventory,'success')
    typed_spec=importlib.util.spec_from_file_location('typed_gate',native.parent/'typed_gate.py');typed=importlib.util.module_from_spec(typed_spec);typed_spec.loader.exec_module(typed)
    typed_path=phase_folder('driver')/'typed-insert/receipt.json';typed_path.parent.mkdir()
    typed_value={'kind':'typed_insert','status':'passed','source':source,'inventory':inventory,'premises':typed.PREMISES,'checks':typed.CHECKS};typed_path.write_text(json.dumps(typed_value))
    validate(root,source,inventory,'success',True)
    try:validate(root,source,inventory,'success');raise AssertionError('unexpected typed receipt admitted on old route')
    except ValueError:pass
    for key,bad in [('source',['old','tree']),('inventory',{}),('premises',[]),('checks',['analysis'])]:
        value=dict(typed_value);value[key]=bad;typed_path.write_text(json.dumps(value))
        try:validate(root,source,inventory,'success',True);raise AssertionError('bad typed receipt admitted')
        except ValueError:pass
    typed_path.unlink()
    try:validate(root,source,inventory,'success',True);raise AssertionError('missing typed receipt admitted')
    except ValueError:pass

    for key,bad in [('source',['old','tree']),('inventory',{}),('premises',[]),('checks',['theorem']),('status','diagnostic')]:
        value=dict(raw_value);value[key]=bad;nested.write_text(json.dumps(value))
        try:validate(root,source,inventory,'success');raise AssertionError('bad nested raw receipt admitted')
        except ValueError:pass
    nested.unlink()
    try:validate(root,source,inventory,'success');raise AssertionError('missing nested raw receipt admitted')
    except ValueError:pass
    nested.write_text(json.dumps(raw_value))
    for result in ('failure','cancelled',None):
        try:validate(root,source,inventory,result);raise AssertionError('matrix failure admitted')
        except ValueError:pass
    receipt=phase_folder('scalars')/'receipt.json';original=receipt.read_text()
    for key,bad in [('source',['old','tree']),('coverage','wrong'),('premises',[]),('inventory',{}),('modes',['create'])]:
        value=json.loads(original);value[key]=bad;receipt.write_text(json.dumps(value))
        try:validate(root,source,inventory,'success');raise AssertionError('stale receipt admitted')
        except ValueError:pass
    receipt.unlink()
    try:validate(root,source,inventory,'success');raise AssertionError('missing receipt admitted')
    except ValueError:pass
print('PASS fixed phase refusal and aggregate missing/stale/failure negatives')

subprocess.run([sys.executable,str(pathlib.Path(__file__).with_name('test_scenarios.py'))],check=True)
