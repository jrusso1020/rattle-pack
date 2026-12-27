"""Fresh installed native app. Runtime diagnostic, never a theorem verdict."""
import os,pathlib,subprocess,tempfile,shutil,json,hashlib
repo=pathlib.Path(__file__).resolve().parents[2]
work=pathlib.Path(tempfile.mkdtemp(prefix='noteslite-installed-'))/'app'
subprocess.run(['python3',str(repo/'native/sqlite/install-consumer.py'),str(work)],check=True)
# Application-owned entry point; installer supplies all adapter/dependency modules.
shutil.copy2(repo/'examples/native-noteslite/main.rs',work/'native/sqlite/adapter/main.rs')
manifest=work/'native/sqlite/adapter/proof-inputs.json'
inventory=json.loads(manifest.read_text())
for name in inventory:inventory[name]=hashlib.sha256((work/name).read_bytes()).hexdigest()
manifest.write_text(json.dumps(inventory,indent=2)+'\n')
subprocess.run(['python3','native/sqlite/adapter/verify_inputs.py'],cwd=work,check=True)
r=subprocess.run(['python3','native/sqlite/adapter/run.py','--runtime-inputs-only'],cwd=work,capture_output=True,text=True)
print(r.stdout);print(r.stderr);r.check_returncode()
w=pathlib.Path(r.stdout.strip().split('OUTPUT ')[-1]);h=pathlib.Path(os.environ['RATTLE_HOME']);root=h/'toolchain/root'
subprocess.run([str(h/'bin/rattle'),'link',str(w/'consumer.o')]+[str(root/f'bazel-out/k8-fastbuild/bin/library/{n}/{n}.rto') for n in ['core','os','access','heap','global','alloc','std','arena','bump']]+['--unproved','--crate-name','sqlite_native_adapter_test','--output',str(w/'noteslite'),'--image',str(w/'consumer.image')],cwd=root,check=True)
for mode in ['exercise','verify']:subprocess.run([str(w/'noteslite'),'sqlite',str(w/'notes.db'),mode],cwd=work,check=True)
print('PASS native SQLite NotesLite fresh install and process reopen; runtime-only')
print('ARTIFACTS',w)

if os.environ.get('NOTESLITE_PG_PORT'):
 for mode in ['exercise','verify']:subprocess.run([str(w/'noteslite'),'pg',os.environ['NOTESLITE_PG_PORT'],mode],cwd=work,check=True)
 print('PASS identical native PG NotesLite service and reopen')
