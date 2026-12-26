"""Build unchanged Notes source as a fresh consumer and exercise its SQLite CLI."""
from contextlib import closing
import http.client
import json
import pathlib
import shutil
import socket
import sqlite3
import subprocess
import tempfile
import time

ROOT = pathlib.Path(__file__).resolve().parents[2]


def main():
    with tempfile.TemporaryDirectory(prefix="sqlite-http-consumer-") as directory:
        work = pathlib.Path(directory)
        manifest = [
            '[package]', 'name="sqlite-notes-consumer"', 'version="0.0.0"',
            'edition="2021"', '[features]', 'default=["rust-compat"]',
            'rust-compat=[]', 'sqlite=[]', '[dependencies]',
        ]
        for name, path in [
            ("pack_sqlite", ROOT / "experiments/sqlite"),
            ("pack_db", ROOT / "crates/db"),
            ("pack_http", ROOT / "crates/http"),
            ("pack_log", ROOT / "crates/log"),
            ("pack_telemetry", ROOT / "crates/telemetry"),
            ("pack_http_server", ROOT / "crates/http_server"),
        ]:
            manifest.append(f"{name}={{path={json.dumps(str(path))}}}")
        (work / "Cargo.toml").write_text("\n".join(manifest) + "\n")
        shutil.copytree(ROOT / "examples/notes/src", work / "src")
        database = work / "notes.db"
        # Keep the production listener configuration and fail if already occupied.
        with socket.socket() as check:
            check.bind(("127.0.0.1", 8080))
        subprocess.run([
            "cargo", "build", "--offline", "--features", "sqlite",
            "--manifest-path", str(work / "Cargo.toml"),
        ], check=True)

        def request(method, path, body=None):
            connection = http.client.HTTPConnection("127.0.0.1", 8080, timeout=3)
            try:
                connection.request(method, path, body, {"Connection": "close"})
                response = connection.getresponse()
                return response.status, response.read()
            finally:
                connection.close()

        binary = work / "target/debug/sqlite-notes-consumer"
        for flags in [("--sqlite", "--telemetry"),
                      ("--sqlite", str(database), "--telemetry"),
                      ("--telemetry", "--sqlite", str(database))]:
            rejected = subprocess.run([binary, *flags], cwd=work, capture_output=True, timeout=3)
            assert rejected.returncode == 2 and b"--telemetry" in rejected.stderr
            assert not database.exists() and not (work / "--telemetry").exists()

        def launch():
            process = subprocess.Popen([
                str(binary),
                "--sqlite", str(database),
            ], stdout=subprocess.DEVNULL)
            for _ in range(100):
                if process.poll() is not None:
                    raise RuntimeError("Notes exited before readiness")
                try:
                    request("GET", "/missing")
                    return process
                except OSError:
                    time.sleep(0.05)
            process.terminate()
            process.wait()
            raise RuntimeError("Notes readiness timeout")

        process = launch()
        try:
            assert request("GET", "/metrics")[0] == 404
            status, note = request("POST", "/notes", b"original")
            assert status == 201, (status, note)
            key = note.decode()
            assert request("PUT", f"/notes/{key}?version=1", b"revised") == (200, b"2")
            assert request("PUT", f"/notes/{key}?version=1", b"stale")[0] == 409
            with closing(sqlite3.connect(database)) as external:
                external.execute("CREATE TRIGGER reject_revision BEFORE INSERT ON note_revisions BEGIN SELECT RAISE(ABORT,'synthetic failure'); END")
                external.commit()
            assert request("PUT", f"/notes/{key}?version=2", b"must rollback")[0] == 500
            assert request("GET", f"/notes/{key}") == (200, b"revised")
            with closing(sqlite3.connect(database)) as external:
                external.execute("DROP TRIGGER reject_revision")
                external.commit()
            assert request("PUT", f"/notes/{key}?version=2", b"recovered") == (200, b"3")
            assert request("GET", f"/notes/{key}/revisions") == (
                200, b"3 recovered\n2 revised\n1 original\n",
            )
        finally:
            process.terminate()
            process.wait()
        process = launch()
        try:
            assert request("GET", f"/notes/{key}") == (200, b"recovered")
        finally:
            process.terminate()
            process.wait()
        print("PASS fresh Notes CLI consumer: HTTP create/revise/stale/revision rollback/recovery/history/restart")


if __name__ == "__main__":
    main()
