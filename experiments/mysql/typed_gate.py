"""Exact owner-branch typed INSERT acceptance within the fixed driver guard."""
import os,pathlib,subprocess,json,hashlib,shutil
OLD=['mn_open','mn_close','mn_prepare','mn_bind','mn_execute','mn_scalar','mn_control','mn_rows','mn_insert_metadata']
PREMISES=sorted(['pack_mysql_typed::tx_boundary::mn_tx_active']+['pack_mysql_native::boundary::'+n for n in OLD]+['pack_mysql_typed::boundary::'+n for n in OLD]+['pack_mysql_typed::blob_boundary::'+n for n in ['mn_bind_blob','mn_blob']])
CHECKS=['analysis','authenticated_model_cache','conditional_build','exact_21_premises','native_typed_create','native_typed_verify','physical_sql','readback_failure_rollback','primary_key_metadata','typed_key_read','typed_key_read_missing_and_errors','typed_key_read_reopen','cargo_public_find_writer_lock','typed_binary_update','typed_single_connection_transaction','typed_transaction_state_engine']
def enabled(value):
 if value not in ('','1'):raise ValueError('invalid typed INSERT mode')
 return value=='1'
def validate(value,source,inventory):
 if value!={'kind':'typed_insert','status':'passed','source':source,'inventory':inventory,'premises':PREMISES,'checks':CHECKS}:raise ValueError('missing, stale or incomplete typed INSERT receipt')
def after_phase(phase,repo,report,work,vendor,flags,watch,log):
 if phase not in ('main','associations','nested','savepoint','driver','owned','version_delete','bulk','scalars','generated'):raise ValueError('invalid phase')
 if not enabled(os.environ.get('MYSQL_TYPED_INSERT_ACCEPTANCE','')) or phase!='driver':return
 dest=report/'typed-insert'
 if dest.exists():raise RuntimeError('fresh typed INSERT report required')
 dest.mkdir();source=subprocess.check_output(['git','rev-parse','HEAD','HEAD^{tree}'],cwd=repo,text=True).splitlines();inventory=json.loads((report.parent/'source-sha256.json').read_text())
 def unchanged():
  if source!=subprocess.check_output(['git','rev-parse','HEAD','HEAD^{tree}'],cwd=repo,text=True).splitlines() or any(hashlib.sha256((repo/n).read_bytes()).hexdigest()!=h for n,h in inventory.items()):raise RuntimeError('typed INSERT source changed')
 unchanged();example=vendor/'examples/native-mysql-typed-consumer'
 include=pathlib.Path(os.environ['MYSQL_TYPED_INCLUDE_DIR']);lib=pathlib.Path(os.environ['MYSQL_TYPED_LIB_DIR']);probe=work/'typed-state-engine'
 subprocess.run(['cc','-std=c11','-Wall','-Wextra','-Werror','-I'+str(include),str(repo/'experiments/mysql/native/test_tx_state_engine.c'),'-L'+str(lib),'-Wl,-rpath,'+str(lib),'-Wl,-l:libmariadb.so.3','-o',str(probe)],check=True,stdout=log,stderr=subprocess.STDOUT,timeout=30)
 subprocess.run([str(probe),os.environ['MYSQL_TEST_PORT']],check=True,stdout=log,stderr=subprocess.STDOUT,timeout=30)
 if json.loads((example/'premises.json').read_text())!=PREMISES:raise RuntimeError('typed INSERT premise scope changed')
 client=work/'typed-insert-consumer';shutil.copytree(example,client);bazel=os.environ['BAZEL'];startup=['--batch','--output_base='+str(work/'typed-insert-output')]
 def query(name,kind,*args):
  text=subprocess.check_output([bazel,*startup,kind,*flags,*args],cwd=client,text=True);(dest/(name+'-'+kind+'.json')).write_text(text);return json.loads(text)
 def analyze(name,target):
  roots=query(name,'cquery','--output=starlark','--starlark:expr=[[f.path for f in target.files.to_list()], [f.path for f in target.output_groups._validation.to_list()] if hasattr(target.output_groups, "_validation") else []]',target)
  graph=query(name,'aquery','--output=jsonproto','--include_artifacts','--include_commandline','deps('+target+')');return roots,graph
 subprocess.run([bazel,*startup,'build',*flags,'--nobuild','//:consumer'],cwd=client,stdout=log,stderr=subprocess.STDOUT,check=True)
 prime='@rattle_pack//ci:model-tests';expected=watch.expected_from_graph(analyze('consumer','//:consumer'),analyze('prime',prime));(dest/'expected-cache.json').write_text(json.dumps(expected));spawn=dest/'preflight.json'
 watch.monitored([bazel,*startup,'build',*flags,'--execution_log_json_file='+str(spawn),prime],client,log,pathlib.Path(os.environ['RATTLE'])/'build/rattle',dest,180);watch.require_hits(spawn.read_text(),expected)
 watch.monitored([bazel,*startup,'build',*flags,'//:consumer'],client,log,pathlib.Path(os.environ['RATTLE'])/'build/rattle',dest,3900)
 binary=client/'bazel-bin/consumer';axioms=pathlib.Path(str(binary)+'.verdict.axioms').read_text();actual=sorted(line.split()[1].rstrip(',') for line in axioms.splitlines() if line.startswith('axiom '));(dest/'actual.axioms').write_text(axioms)
 if actual!=PREMISES:raise RuntimeError('typed INSERT actual premises differ')
 for mode in ['create','verify']:subprocess.run([str(binary),os.environ['MYSQL_TEST_PORT'],mode],check=True,stdout=log,stderr=subprocess.STDOUT,timeout=30)
 sql="SELECT id,IFNULL(CAST(OCTET_LENGTH(payload) AS CHAR),'NULL'),IFNULL(HEX(payload),'NULL'),HEX(label),stamp,IFNULL(HEX(note),'NULL'),IFNULL(CAST(OCTET_LENGTH(note) AS CHAR),'NULL') FROM public.typed_blobs ORDER BY id;SELECT COUNT(*) FROM public.typed_wrong;SELECT COUNT(*) FROM public.typed_decode;SELECT COUNT(*) FROM public.typed_no_key;SELECT COUNT(*) FROM public.typed_text_key;SELECT id,HEX(payload) FROM public.typed_read_wrong;SELECT id,HEX(payload) FROM public.typed_read_decode;SELECT id,OCTET_LENGTH(payload),HEX(payload),HEX(label) FROM public.typed_mutations"
 physical=subprocess.check_output(['docker','exec',os.environ['MYSQL_CONTAINER'],'mysql','-h127.0.0.1','-uroot','--batch','--raw','--skip-column-names','-e',sql],text=True,timeout=30);(dest/'physical-sql.txt').write_text(physical)
 if physical!='1\t4\t00FF8000\t5C7830306666\t19\tNULL\tNULL\n2\t0\t\t66616C6C6261636B\t19\t\t0\n3\tNULL\tNULL\t66616C6C6261636B\t19\t6E6F7465646566\t7\n0\n0\n0\n0\n8\t77726F6E67\n8\t000102\n1\t4\t00FF8000\t5C7830306666\n':raise RuntimeError('typed INSERT physical result differs')
 # No toolchain install or network fallback: this exact runtime check is required.
 toolchain=pathlib.Path(os.environ.get('MYSQL_TYPED_TOOLCHAIN',''))
 if not toolchain.is_absolute():raise RuntimeError('existing pinned Rust toolchain path required')
 rustc=toolchain/'bin/rustc';cargo=toolchain/'bin/cargo'
 versions=[subprocess.check_output([str(tool),'--version'],text=True,timeout=10).strip() for tool in [rustc,cargo]]
 if not versions[0].startswith('rustc 1.100.1 ') or not versions[1].startswith('cargo 1.100.1 '):raise RuntimeError('existing Rust/Cargo 1.100.1 required; no install fallback')
 (dest/'cargo-toolchain.txt').write_text('\n'.join(versions)+'\n')
 include=pathlib.Path(os.environ.get('MYSQL_TYPED_INCLUDE_DIR',''));lib=pathlib.Path(os.environ.get('MYSQL_TYPED_LIB_DIR',''))
 if not include.is_absolute() or not lib.is_absolute() or not (include/'mysql.h').is_file() or not (lib/'libmariadb.so.3').is_file():raise RuntimeError('existing Connector/C layout required')
 env=dict(os.environ,RUSTC=str(rustc),CARGO_HOME=str(work/'typed-cargo-home'),CARGO_TARGET_DIR=str(work/'typed-cargo-target'),CARGO_PROFILE_DEV_DEBUG='0',CARGO_INCREMENTAL='0',MYSQL_INCLUDE_DIR=str(include),MYSQL_LIB_DIR=str(lib))
 subprocess.run([str(cargo),'test','--offline','--manifest-path',str(repo/'experiments/mysql/Cargo.toml'),'--test','typed_insert','--','--exact','explicit_key_defaults_binary_readback_and_rollback'],cwd=repo,env=env,check=True,stdout=log,stderr=subprocess.STDOUT,timeout=120)
 after_cargo=subprocess.check_output(['docker','exec',os.environ['MYSQL_CONTAINER'],'mysql','-h127.0.0.1','-uroot','--batch','--raw','--skip-column-names','-e',sql],text=True,timeout=30)
 if after_cargo!=physical:raise RuntimeError('Cargo update changed native fixture final state')
 txsql='SELECT id,HEX(payload),HEX(label) FROM public.typed_mysql_transactions ORDER BY id'
 txphysical=subprocess.check_output(['docker','exec',os.environ['MYSQL_CONTAINER'],'mysql','-h127.0.0.1','-uroot','--batch','--raw','--skip-column-names','-e',txsql],text=True,timeout=30)
 if txphysical!='1\t00FF8000\t5C7830306666\n2\t\t5C7830306666\n11\t00FF8000\t5C7830306666\n12\t\t5C7830306666\n':raise RuntimeError('typed transaction physical reopen differs')
 (dest/'transaction-physical.txt').write_text(txphysical)
 unchanged();value={'kind':'typed_insert','status':'passed','source':source,'inventory':inventory,'premises':actual,'checks':CHECKS};validate(value,source,inventory);(dest/'receipt.json').write_text(json.dumps(value,sort_keys=True))
