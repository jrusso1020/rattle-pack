"""Physical admission negatives through the conditional public native binary."""
import pathlib,sqlite3,subprocess
SCHEMAS=[
 "CREATE TABLE TyPeD_MuTaTiOnS(id INTEGER PRIMARY KEY,payload BLOB,label TEXT);CREATE TRIGGER mixed_case_after AFTER UPDATE ON TyPeD_MuTaTiOnS BEGIN UPDATE TyPeD_MuTaTiOnS SET label='mutated' WHERE id=NEW.id; END;INSERT INTO TyPeD_MuTaTiOnS VALUES(1,x'00FF8000','original')",
 "CREATE TABLE TyPeD_MuTaTiOnS(id TEXT COLLATE NOCASE PRIMARY KEY,payload BLOB,label TEXT);INSERT INTO TyPeD_MuTaTiOnS VALUES('1',x'00FF8000','original')",
 "CREATE TABLE TyPeD_MuTaTiOnS(id INTEGER,payload BLOB,label TEXT);INSERT INTO TyPeD_MuTaTiOnS VALUES(1,x'00FF8000','first'),(1,x'00FF8000','second')",
 "CREATE TABLE TyPeD_MuTaTiOnS(id INTEGER,part INTEGER,payload BLOB,label TEXT,PRIMARY KEY(id,part));INSERT INTO TyPeD_MuTaTiOnS VALUES(1,1,x'00FF8000','original')",
 "CREATE TABLE TyPeD_MuTaTiOnS(id INTEGER PRIMARY KEY DESC,payload BLOB,label TEXT);INSERT INTO TyPeD_MuTaTiOnS VALUES(1,x'00FF8000','original')",
 "CREATE TABLE TyPeD_MuTaTiOnS(id INT PRIMARY KEY,payload BLOB,label TEXT);INSERT INTO TyPeD_MuTaTiOnS VALUES(1,x'00FF8000','original')",
 "CREATE TABLE TyPeD_MuTaTiOnS(id INTEGER PRIMARY KEY,payload BLOB,label TEXT) WITHOUT ROWID;INSERT INTO TyPeD_MuTaTiOnS VALUES(1,x'00FF8000','original')",
]
def check(binary,root):
 for i,schema in enumerate(SCHEMAS):
  path=pathlib.Path(root)/('rejected-update-'+str(i)+'.db')
  with sqlite3.connect(path) as c:
   c.executescript('CREATE TABLE ordinary(id INTEGER PRIMARY KEY);INSERT INTO ordinary VALUES(17);'+schema)
   before=c.execute('SELECT id,hex(payload),label FROM TyPeD_MuTaTiOnS ORDER BY id').fetchall()
  subprocess.run([str(binary),str(path),'reject-update'],check=True,timeout=30)
  with sqlite3.connect(path) as c:after=c.execute('SELECT id,hex(payload),label FROM TyPeD_MuTaTiOnS ORDER BY id').fetchall()
  if after!=before:raise RuntimeError('rejected update changed physical state: '+str(i))
