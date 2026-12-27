"""Build the example as a fresh path consumer and collect its OTLP requests over TLS."""
import http.server
import json
from pathlib import Path
import ssl
import subprocess
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parent


class Collector(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        raw = self.rfile.read(int(self.headers["Content-Length"]))
        self.server.received.append((self.path, self.headers, raw))
        if self.server.mode == "timeout":
            time.sleep(1)
            return
        code, body = self.server.replies.pop(0)
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


def run(work, tls, mode, replies):
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Collector) as server:
        server.socket = tls.wrap_socket(server.socket, server_side=True)
        server.received = []
        server.mode = mode
        server.replies = replies
        thread = threading.Thread(target=server.serve_forever, args=(0.02,))
        thread.start()
        host = "wrong.test" if mode == "wrong" else "collector.test"
        try:
            result = subprocess.run([
                work / "target/debug/consumer", work / "ca.pem",
                f"https://{host}:{server.server_port}",
            ], check=True, capture_output=True, text=True, timeout=4)
        finally:
            server.shutdown()
            thread.join()
        assert "synthetic-only" not in result.stdout + result.stderr
        lines = result.stdout.splitlines()
        assert len(lines) == 3 and lines[-1] == "Ok(0)", lines
        if mode == "wrong":
            assert not server.received and all("Certificate" in line for line in lines[:2]), lines
            return
        assert len(server.received) == 2 and not replies
        batches = []
        for path, headers, raw in server.received:
            assert path == "/v1/traces" and headers["Content-Type"] == "application/json"
            assert headers.get_all("Authorization") == ["Bearer synthetic-only"]
            assert b"synthetic-only" not in raw
            batches.append(json.loads(raw)["resourceSpans"][0]["scopeSpans"][0]["spans"])
        (server_span, db), (client,) = batches
        assert all(s["traceId"] == "01"*16 for s in (server_span, db, client))
        assert "parentSpanId" not in server_span
        assert db["parentSpanId"] == client["parentSpanId"] == server_span["spanId"] == "02"*8
        assert db["spanId"] == "03"*8 and client["spanId"] == "04"*8
        assert db["status"] == {"code": 2} and db["name"] == "db.client"
        assert db["startTimeUnixNano"] == "1800000000000000005"
        assert [s["kind"] for s in (server_span, db, client)] == [2, 3, 3]
        if mode == "success":
            assert lines[:2] == ["Ok(2)", "Ok(1)"], lines
        elif mode == "timeout":
            assert all("Timeout" in line for line in lines[:2]), lines
        else:
            assert "spans: 2, error: Unconfirmed" in lines[0] and "Status(503)" in lines[1], lines


def main(work):
    (work / "src").mkdir()
    (work / "src/main.rs").write_bytes((ROOT / "examples/local.rs").read_bytes())
    (work / "Cargo.toml").write_text(
        '[package]\nname="consumer"\nversion="0.0.0"\nedition="2021"\n[dependencies]\n'
        f'pack_otlp={{path={json.dumps(str(ROOT))}}}\n')
    subprocess.run(["cargo", "build", "--offline"], cwd=work, check=True)

    def openssl(*args):
        subprocess.run(["openssl", *args], cwd=work, check=True, stdout=subprocess.DEVNULL)

    for name in ("ca", "collector"):
        openssl("req", "-new", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256",
                "-nodes", "-subj", "/CN=" + name, "-out", name+".csr", "-keyout", name+".key")
    (work / "extensions").write_text("basicConstraints=critical,CA:TRUE\n")
    openssl("x509", "-req", "-in", "ca.csr", "-signkey", "ca.key", "-days", "1",
            "-extfile", "extensions", "-out", "ca.pem")
    (work / "extensions").write_text("basicConstraints=CA:FALSE\nsubjectAltName=DNS:collector.test\n")
    openssl("x509", "-req", "-in", "collector.csr", "-CA", "ca.pem", "-CAkey", "ca.key",
            "-CAcreateserial", "-days", "1", "-extfile", "extensions", "-out", "leaf.pem")
    tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    tls.load_cert_chain(work / "leaf.pem", work / "collector.key")
    run(work, tls, "success", [(200, b"{}"), (200, b"{ }\n")])
    run(work, tls, "wrong", [])
    run(work, tls, "reject", [(200, b'{"partialSuccess":{"rejectedSpans":"1"}}'), (503, b"{}")])
    run(work, tls, "timeout", [])
    print("PASS OTLP/HTTP JSON delivery, certificate refusal, partial success, 503 and timeout")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        main(Path(tmp))
