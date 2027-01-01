"""Fresh typed consumer; synthetic disposable PostgreSQL, SQLite and MySQL."""
import os,json
import receipts
from readiness import wait_ready
import hashlib
import pathlib
import shutil
import socket
import subprocess
import tempfile
import time
import uuid

ROOT = pathlib.Path(__file__).resolve().parents[2]

def run(*args):
    return subprocess.run(args, check=True)

def bootstrap_mysql(name, execute=subprocess.run):
    # Trusted static fixture DDL only; application writes retain prepared bindings.
    sql=(ROOT / 'examples/portable-db/mysql-bootstrap.sql').read_text()
    command=['docker','exec','-i',name,'mysql','-h127.0.0.1','--connect-timeout=2','-uroot','--database=public']
    try:
        execute(command,input=sql,text=True,capture_output=True,check=True,timeout=20)
    except subprocess.CalledProcessError as error:
        raise RuntimeError('MySQL static bootstrap/text protocol: '+(error.stderr or 'SQL failed')[-400:]) from error
    except subprocess.TimeoutExpired as error:
        raise RuntimeError('MySQL static bootstrap/text protocol timed out') from error

def main():
    report_dir=pathlib.Path(os.environ['PORTABLE_REPORT_DIR']) if 'PORTABLE_REPORT_DIR' in os.environ else None
    expected=receipts.identity(ROOT)
    if report_dir is not None:
        supplied=json.loads((report_dir/'expected.json').read_text())
        if supplied != expected: raise ValueError('stale expected source identity')
    reports={}

    name = "pack-portable-" + uuid.uuid4().hex[:12]
    image = subprocess.check_output([str(ROOT / "scripts/postgres-image")], text=True).strip()
    mysql_name = name + "-mysql"
    try:
        run("docker", "run", "-d", "--name", name,
            "-e", "POSTGRES_HOST_AUTH_METHOD=trust", "-p", "127.0.0.1::5432", image)
        wait_ready(["docker","exec",name,"psql","-h127.0.0.1","-U","postgres","-d","postgres","-v","ON_ERROR_STOP=1","-tAc","SELECT 1"],15)
        port = subprocess.check_output(["docker", "port", name, "5432/tcp"], text=True).strip().rsplit(":", 1)[1]
        subprocess.run(["docker","exec",name,"psql","-h127.0.0.1","-U","postgres","-d","postgres","-v","ON_ERROR_STOP=1","-c","CREATE DATABASE pages"],check=True,timeout=10)
        run("docker","run","-d","--name",mysql_name,"-e","MYSQL_ALLOW_EMPTY_PASSWORD=yes","-e","MYSQL_ROOT_HOST=%","-p","127.0.0.1::3306","mysql:8.4@sha256:40cbe63f35f4ebcf8261d4bf3eceabce8a7d0043fef38b36315206a0c91a60ea")
        wait_ready(["docker","exec",mysql_name,"mysql","-h127.0.0.1","--connect-timeout=2","-uroot","-e","CREATE DATABASE IF NOT EXISTS public"],60)
        bootstrap_mysql(mysql_name)
        mysql_port=subprocess.check_output(["docker","port",mysql_name,"3306/tcp"],text=True).strip().rsplit(":",1)[1]
        with tempfile.TemporaryDirectory(prefix="pack-portable-") as directory:
            work = pathlib.Path(directory)
            shutil.copytree(ROOT / "examples/portable-db/src", work / "src")
            source = work / "src/main.rs"
            digest = hashlib.sha256(source.read_bytes()).hexdigest()
            assert source.read_bytes() == (ROOT / "examples/portable-db/src/main.rs").read_bytes()
            (work / "Cargo.toml").write_text(
                '[package]\nname="portable-db"\nversion="0.0.0"\nedition="2021"\n[dependencies]\n'
                f'pack_db={{path="{ROOT / "crates/db"}"}}\n'
                f'pack_sqlite={{path="{ROOT / "experiments/sqlite"}"}}\n'
                f'pack_mysql_client={{path="{ROOT / "experiments/mysql"}",features=["savepoints"]}}\n')
            run("cargo", "clippy", "--offline", "--manifest-path", str(work / "Cargo.toml"), "--", "-D", "warnings")
            run("cargo", "build", "--offline", "--manifest-path", str(work / "Cargo.toml"))
            binary = str(work / "target/debug/portable-db")
            for backend, address in [("sqlite",str(work / "pages.db")),("pg",port),("mysql",mysql_port)]:
                run(binary,backend,address,"pages")
                run(binary,backend,address,"edit-verify")
                receipt={'source':expected,'engine':backend,'coverage':receipts.COVERAGE,'status':'passed'}
                reports[backend]=receipt
                if report_dir is not None: (report_dir/(backend+'.json')).write_text(json.dumps(receipt,sort_keys=True)+'\n')
                print(f"PASS {backend}: Date, exact Decimal and wall-clock Time default/NULL/bounds/edit/rollback/ID-reopen",flush=True)
                print(f"PASS {backend}: typed bool/default/NULL/empty/UTF8/mixed-version update + reopen",flush=True)
                print(f"PASS {backend}: atomic version/history, stale unchanged, failed append rollback + reopen, concurrent delete/edit classified",flush=True)
                print(f"PASS {backend}: association single-parent zero/multi/NULL/bound-scope/order/reopen",flush=True)
                print(f"PASS {backend}: identical filtered ticket pages [1,2] [3,4]",flush=True)
            receipts.validate(expected,reports)
            if receipts.identity(ROOT)!=expected: raise ValueError("source changed during execution")
            for backend, address in [("sqlite", str(work / "synthetic.db")), ("pg", port)]:
                run(binary, backend, address, "exercise")
                run(binary, backend, address, "verify")
                print(f"PASS {backend}: identical CRUD/query/rollback; persistence after process reopen", flush=True)
            for arguments in [("unknown", "unused", "exercise"), ("pg", "invalid", "exercise"), ("sqlite", ":memory:", "exercise")]:
                if subprocess.run([binary, *arguments]).returncode == 0:
                    raise AssertionError("invalid configuration accepted")
            with socket.socket() as reserved:
                reserved.bind(("127.0.0.1", 0))  # Bound, deliberately not listening.
                refused = subprocess.run([binary, "pg", str(reserved.getsockname()[1]), "verify"], capture_output=True, text=True)
                assert refused.returncode != 0
                assert "PostgreSQL connect/migrate" in refused.stderr
                print("PASS PostgreSQL refused connection classified at connect/migrate", flush=True)
            print("PASS shared consumer source SHA256=" + digest, flush=True)
    finally:
        subprocess.run(["docker","rm","-fv",mysql_name],check=False)
        subprocess.run(["docker", "rm", "-fv", name], check=False)

if __name__ == "__main__":
    main()
