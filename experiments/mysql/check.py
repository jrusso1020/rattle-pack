"""Opt-in, local synthetic engine test; requires matching Connector/C dev setup."""
import os
import pathlib
import subprocess
import tempfile
import time
import uuid
ROOT=pathlib.Path(__file__).resolve().parent
IMAGE='mysql:8.4@sha256:40cbe63f35f4ebcf8261d4bf3eceabce8a7d0043fef38b36315206a0c91a60ea'
def main():
    for key in ['MYSQL_INCLUDE_DIR','MYSQL_LIB_DIR']:
        if not os.environ.get(key): raise RuntimeError(key+' must identify matching official Connector/C development files')
    name='pack-mysql-'+uuid.uuid4().hex[:12]
    try:
        subprocess.run(['docker','run','-d','--name',name,'-e','MYSQL_ALLOW_EMPTY_PASSWORD=yes','-e','MYSQL_ROOT_HOST=%','-p','127.0.0.1::3306',IMAGE],check=True)
        for _ in range(120):
            if subprocess.run(['docker','exec',name,'mysql','-h127.0.0.1','-uroot','-e','CREATE DATABASE IF NOT EXISTS public'],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL).returncode==0:break
            time.sleep(.5)
        else: raise RuntimeError('MySQL initialization timed out')
        port=subprocess.check_output(['docker','port',name,'3306/tcp'],text=True).strip().rsplit(':',1)[1]
        env=dict(os.environ,MYSQL_TEST_PORT=port)
        with tempfile.TemporaryDirectory(prefix='mysql-fresh-') as directory:
            p=pathlib.Path(directory);(p/'tests').mkdir();(p/'src').mkdir();(p/'src/lib.rs').write_text('pub use pack_mysql_client::*;\n')
            for source in (ROOT/'tests').glob('*.rs'):
                (p/'tests'/source.name).write_bytes(source.read_bytes())
            (p/'Cargo.toml').write_text('[package]\nname="mysql-fresh"\nversion="0.0.0"\nedition="2021"\n[dependencies]\npack_mysql_client={path="'+str(ROOT)+'"}\npack_db={path="'+str(ROOT.parents[1]/'crates/db')+'"}\n')
            subprocess.run(['cargo','clippy','--offline','--manifest-path',str(p/'Cargo.toml'),'--all-targets','--','-D','warnings'],check=True,env=env)
            subprocess.run(['cargo','test','--offline','--manifest-path',str(p/'Cargo.toml')],check=True,env=env)
        print('PASS fresh real MySQL client + constrained shared typed adapter; native proof NOT established',flush=True)
    finally:subprocess.run(['docker','rm','-fv',name],check=False)
if __name__=='__main__':main()
