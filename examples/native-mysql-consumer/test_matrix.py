import subprocess,sys,tempfile,pathlib,json,copy,importlib.util,os
from unittest.mock import patch
from aggregate import validate
from phase_policy import PHASES,coverage_for
import scenario_policy
native=pathlib.Path(__file__).resolve().parents[2]/'experiments/mysql/native'
spec=importlib.util.spec_from_file_location('guard',native/'hosted_guard.py');guard=importlib.util.module_from_spec(spec);spec.loader.exec_module(guard)
for bad in ('','all','unknown'):
    with patch.dict(os.environ,{'MYSQL_PROOF_PHASE':bad}):
        try:guard.command('',None,None,None,None);raise AssertionError('invalid phase admitted')
        except RuntimeError as error:assert 'fixed MYSQL_PROOF_PHASE' in str(error)
with tempfile.TemporaryDirectory() as directory:
    root=pathlib.Path(directory);source=['head','tree'];inventory={'source':'hash'}
    for phase in PHASES:
        folder=root/phase;folder.mkdir()
        value={'phase':phase,'source':source,'inventory':inventory,'coverage':coverage_for(phase),'premises':sorted('pack_mysql_native::boundary::'+x for x in ['mn_open','mn_close','mn_prepare','mn_bind','mn_execute','mn_scalar','mn_control','mn_rows','mn_insert_metadata']),'modes':['create','verify'],'status':'passed'}
        if phase=='main':value['premises']=sorted(value['premises']+[scenario_policy.SAVEPOINT_PREMISE])
        (folder/'receipt.json').write_text(json.dumps(value))
    for name in scenario_policy.SCENARIOS:
        folder=root/'main/scenarios'/name;folder.mkdir(parents=True)
        (folder/'receipt.json').write_text(json.dumps(scenario_policy.receipt(name,source,inventory)))
    raw_spec=importlib.util.spec_from_file_location('raw_gate',native.parent/'blob-driver/gate.py');raw=importlib.util.module_from_spec(raw_spec);raw_spec.loader.exec_module(raw)
    nested=root/'main/raw-blob/receipt.json';nested.parent.mkdir()
    raw_value={'status':'passed','source':source,'inventory':inventory,'premises':raw.PREMISES,'checks':raw.CHECKS}
    nested.write_text(json.dumps(raw_value))
    validate(root,source,inventory,'success')
    typed_spec=importlib.util.spec_from_file_location('typed_gate',native.parent/'typed_gate.py');typed=importlib.util.module_from_spec(typed_spec);typed_spec.loader.exec_module(typed)
    typed_path=root/'main/typed-insert/receipt.json';typed_path.parent.mkdir()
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
    receipt=root/'scalars/receipt.json';original=receipt.read_text()
    for key,bad in [('source',['old','tree']),('coverage','wrong'),('premises',[]),('inventory',{}),('modes',['create'])]:
        value=json.loads(original);value[key]=bad;receipt.write_text(json.dumps(value))
        try:validate(root,source,inventory,'success');raise AssertionError('stale receipt admitted')
        except ValueError:pass
    receipt.unlink()
    try:validate(root,source,inventory,'success');raise AssertionError('missing receipt admitted')
    except ValueError:pass
print('PASS fixed phase refusal and aggregate missing/stale/failure negatives')

subprocess.run([sys.executable,str(pathlib.Path(__file__).with_name('test_scenarios.py'))],check=True)
