"""Require exact current-source receipts for every independent fixed phase."""
import pathlib,json,subprocess,hashlib,os,sys
from phase_policy import PHASES,coverage_for

def validate(root,source,inventory,result):
    if result!='success':raise ValueError('matrix did not succeed')
    found=list(root.rglob('receipt.json'))
    if len(found)!=3:raise ValueError('missing or duplicate receipts')
    seen=set()
    for path in found:
        value=json.loads(path.read_text());phase=value.get('phase')
        if phase not in PHASES or phase in seen:raise ValueError('unexpected phase')
        seen.add(phase)
        expected=sorted('pack_mysql_native::boundary::'+x for x in ['mn_open','mn_close','mn_prepare','mn_bind','mn_execute','mn_scalar','mn_control','mn_rows','mn_insert_metadata'])
        if value!={'phase':phase,'source':source,'inventory':inventory,'coverage':coverage_for(phase),'premises':expected,'modes':['create','verify'],'status':'passed'}:
            raise ValueError('stale or incomplete receipt: '+phase)
    if seen!=set(PHASES):raise ValueError('incomplete phase inventory')

if __name__=='__main__':
    repo=pathlib.Path(__file__).resolve().parents[2]
    source=subprocess.check_output(['git','rev-parse','HEAD','HEAD^{tree}'],cwd=repo,text=True).splitlines()
    files=subprocess.check_output(['git','ls-files'],cwd=repo,text=True).splitlines()
    inventory={p:hashlib.sha256((repo/p).read_bytes()).hexdigest() for p in files if (repo/p).is_file()}
    validate(pathlib.Path(sys.argv[1]),source,inventory,os.environ.get('PHASE_RESULT'))
    print('PASS all three exact-source conditional proofs and real create/reopen receipts')
