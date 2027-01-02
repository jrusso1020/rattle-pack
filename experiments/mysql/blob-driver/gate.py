"""Append private raw-driver acceptance only to the fixed driver phase."""
import hashlib,json,os,pathlib,subprocess,sys,re
PREMISES=sorted(['mysql_raw_blob::boundary::'+n for n in ['mn_open','mn_close','mn_prepare','mn_bind','mn_execute','mn_scalar','mn_control','mn_insert_metadata']]+['mysql_raw_blob::blob_boundary::'+n for n in ['mn_bind_blob','mn_blob']])
CHECKS=['theorem','typing','conditional_verdict','native_engine_create','native_engine_verify','oversized_result_rejected','duplicate_rows_rejected','physical_sql']
def validate(value,source,inventory,native=False):
 expected={'status':'passed','source':source,'inventory':inventory,'premises':PREMISES,'checks':CHECKS[:-1] if native else CHECKS}
 if value!=expected:raise RuntimeError('missing, stale or incomplete raw BLOB acceptance')
def physical_sql(report):
 container=os.environ.get('MYSQL_CONTAINER','')
 if not re.fullmatch(r'pack-native-mysql-[A-Za-z0-9_.-]+',container):raise RuntimeError('owned synthetic MySQL container required')
 sql="SELECT id,IFNULL(CAST(OCTET_LENGTH(payload) AS CHAR),'NULL'),IFNULL(HEX(payload),'NULL') FROM public.raw_blobs ORDER BY id;SELECT TABLE_NAME,DATA_TYPE,IFNULL(CHARACTER_SET_NAME,'NULL') FROM information_schema.COLUMNS WHERE TABLE_SCHEMA='public' AND TABLE_NAME IN ('raw_blobs','raw_large') AND COLUMN_NAME='payload' ORDER BY TABLE_NAME;SELECT OCTET_LENGTH(payload) FROM public.raw_large WHERE id=1;SELECT COUNT(*) FROM public.raw_blobs WHERE id=4;SELECT COUNT(*) FROM public.raw_blobs WHERE id IN(1,2);SELECT HEX(label),OCTET_LENGTH(label) FROM public.raw_text"
 text=subprocess.check_output(['docker','exec',container,'mysql','-h127.0.0.1','-uroot','--batch','--raw','--skip-column-names','-e',sql],text=True,timeout=30)
 (report/'physical-sql.txt').write_text(text)
 expected='1\t4\t00FF8000\n2\t0\t\n3\tNULL\tNULL\nraw_blobs\tblob\tNULL\nraw_large\tblob\tNULL\n4096\n0\n2\n5C7830306666\t6\n'
 if text!=expected:raise RuntimeError('raw BLOB physical SQL mismatch')
def native_layout(home):
 layout=pathlib.Path(home)
 for name in ['bin/rattle','toolchain/steps/bodies.args','toolchain/steps/theorem.args','toolchain/steps/verdict.args']:
  if not (layout/name).is_file():raise RuntimeError('incomplete private native layout')
 if not (layout/'toolchain/root').is_dir():raise RuntimeError('missing private native root')
def after_phase(phase,repo,report):
 if phase not in ('main','associations','nested','savepoint','driver','owned','version_delete','bulk','scalars','generated'):raise RuntimeError('invalid fixed phase')
 if phase!='driver':return
 folder=report/'raw-blob'
 if folder.exists():raise RuntimeError('fresh raw BLOB acceptance report required')
 source=subprocess.check_output(['git','rev-parse','HEAD','HEAD^{tree}'],cwd=repo,text=True).splitlines()
 inventory=json.loads((report.parent/'source-sha256.json').read_text())
 if any(hashlib.sha256((repo/n).read_bytes()).hexdigest()!=h for n,h in inventory.items()):raise RuntimeError('source inventory changed')
 home=os.environ.get('MYSQL_RAW_RATTLE_HOME')
 if not home:raise RuntimeError('pinned private native layout required')
 native_layout(home)
 subprocess.run([sys.executable,str(repo/'experiments/mysql/blob-driver/run.py'),str(folder)],check=True,env={**os.environ,'RATTLE_HOME':home,'MYSQL_RAW_BLOB_INVENTORY':str(report.parent/'source-sha256.json')})
 evidence=json.loads((folder/'native-evidence.json').read_text())
 validate(evidence,source,inventory,native=True)
 physical_sql(folder)
 evidence['checks']=CHECKS
 validate(evidence,source,inventory)
 if source!=subprocess.check_output(['git','rev-parse','HEAD','HEAD^{tree}'],cwd=repo,text=True).splitlines() or any(hashlib.sha256((repo/n).read_bytes()).hexdigest()!=h for n,h in inventory.items()):raise RuntimeError('source changed during raw BLOB acceptance')
 (folder/'receipt.json').write_text(json.dumps(evidence,sort_keys=True))
