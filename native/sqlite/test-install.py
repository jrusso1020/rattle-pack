"""Install-only regression checks; no compiler/proof is started."""
import hashlib,json,pathlib,subprocess,tempfile,shutil
repo=pathlib.Path(__file__).resolve().parents[2]
with tempfile.TemporaryDirectory() as d:
 root=pathlib.Path(d);checkout=root/'source'
 subprocess.run(['git','clone','--quiet','--no-hardlinks',str(repo),str(checkout)],check=True)
 # Exercise the proposed installer even before its commit exists.
 shutil.copy2(repo/'native/sqlite/install-consumer.py',checkout/'native/sqlite/install-consumer.py')
 def run(dest,ok):
  r=subprocess.run(['python3',str(checkout/'native/sqlite/install-consumer.py'),str(dest)],capture_output=True)
  assert (r.returncode==0)==ok,r.stderr.decode()
 target=root/'consumer';run(target,True)
 inventory=json.loads((target/'SOURCE.json').read_text())
 assert not (target/'.git').exists()
 for name,digest in inventory['sha256'].items():assert hashlib.sha256((target/name).read_bytes()).hexdigest()==digest
 before=(target/'SOURCE.json').read_bytes();run(target,False);assert before==(target/'SOURCE.json').read_bytes()
 link=root/'link';link.symlink_to(root/'missing');run(link,False);assert link.is_symlink()
 for i,name in enumerate(['native/sqlite/adapter/proof-inputs.json','native/sqlite/adapter/driver.rs']):
  source=checkout/name;original=source.read_bytes();source.write_bytes(original+b'\n')
  dest=root/('dirty'+str(i));run(dest,False);assert not dest.exists();source.write_bytes(original)
 print('PASS fresh independent inventory, existing/symlink rejection, dirty manifest/source refusal')
