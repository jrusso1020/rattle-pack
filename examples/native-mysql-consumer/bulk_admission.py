"""Required real-engine probes on this job's owned disposable database."""
import json,os,pathlib,re,subprocess

def check(binary,port,container,report,log,repo):
 if not re.fullmatch(r'pack-native-mysql-[A-Za-z0-9_.-]+',container):raise RuntimeError('owned bulk test container required')
 def sql(text):
  value=subprocess.check_output(['docker','exec',container,'mysql','-h127.0.0.1','-uroot','--batch','--raw','--skip-column-names','--database=public','-e',text],text=True,timeout=20)
  with (report/'admission-sql.txt').open('a') as output:output.write(text+'\n'+value)
  return value
 include=pathlib.Path('/usr/include/mariadb');lib=pathlib.Path('/usr/lib/x86_64-linux-gnu')
 if not (include/'mysql.h').is_file() or not (lib/'libmariadb.so.3').is_file():raise RuntimeError('existing Connector layout required')
 probe=report/'bulk-mdl-engine'
 subprocess.run(['cc','-std=c11','-Wall','-Wextra','-Werror','-I'+str(include),str(repo/'experiments/mysql/c/test_bulk_mdl_engine.c'),'-L'+str(lib),'-Wl,-rpath,'+str(lib),'-Wl,-l:libmariadb.so.3','-o',str(probe)],check=True,stdout=log,stderr=subprocess.STDOUT,timeout=30)
 subprocess.run([str(probe),port],check=True,stdout=log,stderr=subprocess.STDOUT,timeout=30)
 sql('CREATE TABLE bulk_probe_effects(id BIGINT) ENGINE=MyISAM;ALTER TABLE portable_bulk_rows ENGINE=MyISAM')
 if sql("SELECT ENGINE FROM information_schema.TABLES WHERE TABLE_SCHEMA='public' AND TABLE_NAME='portable_bulk_rows'")!='MyISAM\n':raise RuntimeError('MyISAM probe setup mismatch')
 subprocess.run([str(binary),port,'reject'],check=True,stdout=log,stderr=subprocess.STDOUT,timeout=30)
 if sql('SELECT COUNT(*) FROM portable_bulk_rows;SELECT COUNT(*) FROM bulk_probe_effects')!='0\n0\n':raise RuntimeError('nontransactional table was mutated')
 sql('ALTER TABLE portable_bulk_rows ENGINE=InnoDB;CREATE TRIGGER bulk_probe_before BEFORE INSERT ON portable_bulk_rows FOR EACH ROW INSERT INTO bulk_probe_effects VALUES(NEW.id)')
 if sql("SELECT COUNT(*) FROM information_schema.TRIGGERS WHERE TRIGGER_SCHEMA='public' AND EVENT_OBJECT_TABLE='portable_bulk_rows'")!='1\n':raise RuntimeError('trigger probe setup mismatch')
 subprocess.run([str(binary),port,'reject'],check=True,stdout=log,stderr=subprocess.STDOUT,timeout=30)
 if sql('SELECT COUNT(*) FROM portable_bulk_rows;SELECT COUNT(*) FROM bulk_probe_effects')!='0\n0\n':raise RuntimeError('trigger side effect was committed')
 sql('DROP TRIGGER bulk_probe_before;DROP TABLE bulk_probe_effects')
 if sql("SELECT ENGINE FROM information_schema.TABLES WHERE TABLE_SCHEMA='public' AND TABLE_NAME='portable_bulk_rows';SELECT COUNT(*) FROM information_schema.TRIGGERS WHERE TRIGGER_SCHEMA='public' AND EVENT_OBJECT_TABLE='portable_bulk_rows'")!='InnoDB\n0\n':raise RuntimeError('bulk admission fixture cleanup mismatch')
 (report/'bulk-admission.json').write_text(json.dumps({'myisam_rejected':True,'trigger_rejected':True,'physical_zero':True,'mdl_blocks_ddl_until_transaction_end':True},sort_keys=True))
