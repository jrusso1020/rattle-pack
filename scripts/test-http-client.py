#!/usr/bin/env python3
"""Run the actual client executable against bounded synthetic loopback upstreams."""
import argparse
import collections
import http.server
import socket
import subprocess
import threading
import time

counts = collections.Counter()
requests = []
lock = threading.Lock()
class Mock(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def log_message(self, *_):
        pass
    def do_HEAD(self):
        self.handle_request()
    def do_GET(self):
        self.handle_request()
    def do_POST(self):
        self.handle_request()
    def handle_request(self):
        length = int(self.headers.get("Content-Length", "0"))
        assert 0 <= length <= 65536
        body = self.rfile.read(length)
        with lock:
            counts[self.path] += 1
            requests.append((self.command, self.path, self.headers, body))
        assert self.headers["Host"] == f"upstream.test:{self.server.server_port}"
        assert self.headers["Connection"] == "close"
        assert self.headers["Accept-Encoding"] == "identity"
        self.close_connection = True
        try:
            if self.path == "/fixed":
                self.wfile.write(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nX-Repeat: one\r\nx-repeat: two\r\n\r\nhello")
            elif self.path == "/chunked":
                wire = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nhe\r\n3\r\nllo\r\n0\r\nX-End: yes\r\n\r\n"
                for byte in wire:
                    self.wfile.write(bytes([byte]))
            elif self.path == "/eof":
                self.wfile.write(b"HTTP/1.0 200 OK\r\n\r\nclosed")
            elif self.path == "/head":
                self.wfile.write(b"HTTP/1.1 200 OK\r\nContent-Length: 999999\r\n\r\n")
            elif self.path == "/info":
                self.wfile.write(b"HTTP/1.1 103 Early Hints\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nfinal")
            elif self.path == "/missing":
                self.wfile.write(b"HTTP/1.1 404 Missing\r\nContent-Length: 0\r\n\r\n")
            elif self.path == "/post":
                assert body == b'{"value":7}' and self.headers["Content-Type"] == "application/json"
                assert self.headers["Authorization"] == "Bearer synthetic-only"
                self.wfile.write(b"HTTP/1.1 201 Created\r\nContent-Length: 5\r\n\r\nsaved")
            elif self.path == "/redirect":
                self.wfile.write(b"HTTP/1.1 307 Temporary Redirect\r\nLocation: http://127.0.0.1:" + str(trap.server_port).encode() + b"/credential-trap\r\nContent-Length: 0\r\n\r\n")
            elif self.path == "/uncertain":
                self.wfile.write(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nx")
            elif self.path == "/large":
                self.wfile.write(b"HTTP/1.1 200 OK\r\nContent-Length: 9999\r\n\r\n")
            elif self.path == "/ambiguous":
                self.wfile.write(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nTransfer-Encoding: chunked\r\n\r\n")
            elif self.path == "/bad-chunk":
                self.wfile.write(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nz\r\n")
            elif self.path == "/bighead":
                self.wfile.write(b"HTTP/1.1 200 OK\r\nX-Large: " + b"x" * 300 + b"\r\nContent-Length: 0\r\n\r\n")
            elif self.path == "/metadata":
                self.wfile.write(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n" + b"0" * 130 + b"\r\n\r\n")
            elif self.path == "/trickle":
                self.wfile.write(b"HTTP/1.1 200 OK\r\nContent-Length: 20\r\n\r\n")
                for _ in range(20):
                    self.wfile.write(b"x")
                    self.wfile.flush()
                    time.sleep(0.08)
            elif self.path == "/hold":
                time.sleep(0.3)
                self.wfile.write(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
            else:
                raise AssertionError("unexpected request")
        except (BrokenPipeError, ConnectionResetError):
            pass
class Server(http.server.ThreadingHTTPServer):
    daemon_threads = True
class Trap(http.server.BaseHTTPRequestHandler):
    def handle(self):
        with lock:
            counts["credential-trap"] += 1
    def log_message(self, *_):
        pass

def check(binary):
    global trap
    trap = Server(("127.0.0.1", 0), Trap)
    mock = Server(("127.0.0.1", 0), Mock)
    threads = [threading.Thread(target=server.serve_forever, daemon=True) for server in (mock, trap)]
    for thread in threads:
        thread.start()
    refused = socket.socket()
    refused.bind(("127.0.0.1", 0))
    try:
        result = subprocess.run([binary, str(mock.server_port), str(refused.getsockname()[1])], capture_output=True, text=True, timeout=15)
        assert result.returncode == 0, (result.stdout, result.stderr)
        assert counts["credential-trap"] == 0, "redirect forwarded a request/credentials"
        assert counts["/redirect"] == 1 and counts["/uncertain"] == 1, "non-idempotent request replayed"
        assert counts["/fixed"] == 2, "busy request reached the upstream or unexpected retry"
        assert all(body == b"{}" for _, path, _, body in requests if path in ("/redirect", "/uncertain"))
        assert "synthetic-only" not in result.stdout + result.stderr
        print(result.stdout.strip())
        print("Independent upstream observed one attempt per POST, no redirect target contact, validated head/body and no secret output.")
    finally:
        refused.close()
        for server in (mock, trap):
            server.shutdown()
            server.server_close()
        for thread in threads:
            thread.join(timeout=2)
if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary")
    check(parser.parse_args().binary)
