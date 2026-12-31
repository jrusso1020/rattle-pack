"""Opt-in typed INSERT fresh package acceptance. No unproved fallback."""
import os,pathlib,subprocess,tempfile,tarfile,shutil,sqlite3,json,hashlib
repo=pathlib.Path(__file__).resolve().parents[2]
def run(args,cwd=None):subprocess.run(args,cwd=cwd,check=True,timeout=3900)
with tempfile.TemporaryDirectory(prefix='sqlite-typed-consumer-') as directory:
 root=pathlib.Path(directory);vendor=root/'vendor';vendor.mkdir();archive=root/'source.tar'
 with archive.open('wb') as out:subprocess.run(['git','archive','HEAD'],cwd=repo,stdout=out,check=True)
 with tarfile.open(archive) as t:t.extractall(vendor,filter='data')
 client=root/'consumer';shutil.copytree(vendor/'examples/native-sqlite-typed-consumer',client)
 bazel=os.environ['BAZEL'];flags=['--override_module=rattle='+os.environ['RATTLE'],'--override_module=rattle_pack='+str(vendor),'--define=checked=take','--jobs=1']
 run([bazel,'--batch','build',*flags,'--nobuild','//:consumer'],client)
 run([bazel,'--batch','build',*flags,'//:consumer'],client)
 binary=client/'bazel-bin/consumer';text=pathlib.Path(str(binary)+'.verdict.axioms').read_text();actual=sorted(l.split()[1].rstrip(',') for l in text.splitlines() if l.startswith('axiom '));expected=json.loads((client/'premises.json').read_text());assert actual==expected,(actual,expected)
 database=root/'actual.db'
 with sqlite3.connect(database) as c:c.executescript("CREATE TABLE typed_transactions(id INTEGER PRIMARY KEY ON CONFLICT ROLLBACK,payload BLOB,label TEXT);CREATE TABLE typed_mutations(id INTEGER PRIMARY KEY,payload BLOB,label TEXT);CREATE TABLE ordinary(id INTEGER PRIMARY KEY);INSERT INTO ordinary VALUES(17);CREATE TABLE blobs(id INTEGER PRIMARY KEY,payload BLOB,label TEXT);CREATE TABLE wrong_blobs(id INTEGER PRIMARY KEY,payload BLOB DEFAULT 'wrong');")
 run([str(binary),str(database),'create'])
 with sqlite3.connect(database) as c:c.execute("INSERT INTO wrong_blobs VALUES(2,'wrong')")
 run([str(binary),str(database),'verify'])
 with sqlite3.connect(database) as c:c.execute('DELETE FROM wrong_blobs WHERE id=2')
 import importlib.util
 spec=importlib.util.spec_from_file_location('update_policy',client/'update_policy.py');policy=importlib.util.module_from_spec(spec);spec.loader.exec_module(policy);policy.check(binary,root)
 with sqlite3.connect(database) as c:
  assert c.execute('SELECT id FROM ordinary').fetchall()==[(17,)]
  assert c.execute('SELECT typeof(payload),length(payload),hex(payload),label FROM typed_mutations').fetchall()==[('blob',4,'00FF8000',r'\x00ff')]
  assert c.execute('SELECT id,typeof(payload),length(payload),hex(payload),label FROM typed_transactions ORDER BY id').fetchall()==[(1,'blob',4,'00FF8000',r'\x00ff'),(2,'blob',0,'',r'\x00ff')]
  rows=c.execute('SELECT typeof(payload),length(payload),hex(payload),label FROM blobs ORDER BY id').fetchall();assert rows==[('blob',4,'00FF8000',r'\x00ff'),('blob',0,'',r'\x00ff'),('null',None,'',r'\x00ff')],rows;assert c.execute('SELECT count(*) FROM wrong_blobs').fetchone()==(0,)
 print('PASS fresh package conditional verdict/typed INSERT/default failure rollback/physical storage reopen; no typed SELECT support')
