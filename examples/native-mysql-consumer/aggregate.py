"""Require exact current-source receipts for every independent fixed phase."""
import pathlib,json,subprocess,hashlib,os,sys,importlib.util
from phase_policy import PHASES,coverage_for,scenarios_for,receipt as phase_receipt
import scenario_policy

def validate(root,source,inventory,result,typed_insert=False):
    if result!='success':raise ValueError('matrix did not succeed')
    found=list(root.rglob('receipt.json'))
    if len(found)!=(len(PHASES)+len(scenario_policy.SCENARIOS)+1+int(typed_insert)):raise ValueError('missing or duplicate receipts')
    seen=set();nested=[];folders={}
    for path in found:
        value=json.loads(path.read_text());phase=value.get('phase')
        if phase is None:
            nested.append((path,value));continue
        if phase not in PHASES or phase in seen:raise ValueError('unexpected phase')
        if path!=root/('native-mysql-package-evidence-'+phase)/phase/'receipt.json':raise ValueError('unexpected phase receipt path')
        folders[phase]=path.parent
        seen.add(phase)
        if value!=phase_receipt(phase,source,inventory):raise ValueError('stale or incomplete receipt: '+phase)
    if seen!=set(PHASES):raise ValueError('incomplete phase inventory')
    driver=folders['driver'];required={driver/'raw-blob'/'receipt.json'}
    names=[]
    for phase in PHASES:
        for name in scenarios_for(phase):
            names.append(name);path=folders[phase]/'scenarios'/name/'receipt.json';required.add(path)
            if not path.is_file() or json.loads(path.read_text())!=scenario_policy.receipt(name,source,inventory):raise ValueError('missing, swapped or stale scenario: '+name)
    if len(names)!=len(set(names)) or set(names)!=set(scenario_policy.SCENARIOS):raise ValueError('scenario shard union is not exact')
    if typed_insert:required.add(driver/'typed-insert'/'receipt.json')
    if {p for p,v in nested}!=required:raise ValueError('missing, duplicate or misplaced nested receipt')
    values=dict(nested)
    module=pathlib.Path(__file__).resolve().parents[2]/'experiments/mysql/blob-driver/gate.py'
    spec=importlib.util.spec_from_file_location('raw_gate',module);raw=importlib.util.module_from_spec(spec);spec.loader.exec_module(raw)
    try:raw.validate(values[driver/'raw-blob'/'receipt.json'],source,inventory)
    except RuntimeError as error:raise ValueError(str(error)) from error
    if typed_insert:
        module=pathlib.Path(__file__).resolve().parents[2]/'experiments/mysql/typed_gate.py'
        spec=importlib.util.spec_from_file_location('typed_gate',module);typed=importlib.util.module_from_spec(spec);spec.loader.exec_module(typed)
        typed.validate(values[driver/'typed-insert'/'receipt.json'],source,inventory)



if __name__=='__main__':
    repo=pathlib.Path(__file__).resolve().parents[2]
    source=subprocess.check_output(['git','rev-parse','HEAD','HEAD^{tree}'],cwd=repo,text=True).splitlines()
    files=subprocess.check_output(['git','ls-files'],cwd=repo,text=True).splitlines()
    inventory={p:hashlib.sha256((repo/p).read_bytes()).hexdigest() for p in files if (repo/p).is_file()}
    flag=os.environ.get('MYSQL_TYPED_INSERT_ACCEPTANCE','')
    if flag not in ('','1'):raise ValueError('invalid typed INSERT mode')
    validate(pathlib.Path(sys.argv[1]),source,inventory,os.environ.get('PHASE_RESULT'),flag=='1')
    print('PASS all fixed-shard exact-source conditional proofs and real create/reopen receipts')
