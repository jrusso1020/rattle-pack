"""Fresh typed consumer; synthetic disposable PostgreSQL and SQLite only."""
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

def main():
    name = "pack-portable-" + uuid.uuid4().hex[:12]
    image = subprocess.check_output([str(ROOT / "scripts/postgres-image")], text=True).strip()
    try:
        run("docker", "run", "-d", "--name", name,
            "-e", "POSTGRES_HOST_AUTH_METHOD=trust", "-p", "127.0.0.1::5432", image)
        for _ in range(60):
            ready = subprocess.run(["docker", "exec", name, "pg_isready", "-U", "postgres"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            if ready.returncode == 0:
                break
            time.sleep(0.25)
        else:
            raise RuntimeError("disposable PostgreSQL did not become ready")
        port = subprocess.check_output(["docker", "port", name, "5432/tcp"], text=True).strip().rsplit(":", 1)[1]
        with tempfile.TemporaryDirectory(prefix="pack-portable-") as directory:
            work = pathlib.Path(directory)
            shutil.copytree(ROOT / "examples/portable-db/src", work / "src")
            source = work / "src/main.rs"
            digest = hashlib.sha256(source.read_bytes()).hexdigest()
            assert source.read_bytes() == (ROOT / "examples/portable-db/src/main.rs").read_bytes()
            (work / "Cargo.toml").write_text(
                '[package]\nname="portable-db"\nversion="0.0.0"\nedition="2021"\n[dependencies]\n'
                f'pack_db={{path="{ROOT / "crates/db"}"}}\n'
                f'pack_sqlite={{path="{ROOT / "experiments/sqlite"}"}}\n')
            run("cargo", "clippy", "--offline", "--manifest-path", str(work / "Cargo.toml"), "--", "-D", "warnings")
            run("cargo", "build", "--offline", "--manifest-path", str(work / "Cargo.toml"))
            binary = str(work / "target/debug/portable-db")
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
        subprocess.run(["docker", "rm", "-fv", name], check=False)

if __name__ == "__main__":
    main()
