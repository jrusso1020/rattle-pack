"""Exercise an actual consumer with disposable OpenSSL credentials on loopback."""
from contextlib import ExitStack
from pathlib import Path
import errno
import os
import socket
import ssl
import subprocess
import sys
import tempfile
import time


def issue(name, issuer=None, leaf=False, expired=False):
    def openssl(*args):
        subprocess.run(["openssl", *args], check=True, stdout=subprocess.DEVNULL)

    openssl("req", "-new", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256",
            "-nodes", "-subj", "/CN=" + name, "-out", name + ".csr", "-keyout", name + ".key")
    Path("extensions").write_text(
        "basicConstraints=critical,CA:FALSE\nsubjectAltName=DNS:upstream.test\n"
        "extendedKeyUsage=serverAuth\n" if leaf else
        "basicConstraints=critical,CA:TRUE\nkeyUsage=critical,keyCertSign,cRLSign\n")
    signer = (["-CA", issuer + ".pem", "-CAkey", issuer + ".key", "-CAcreateserial"]
              if issuer else ["-signkey", name + ".key"])
    openssl("x509", "-req", "-in", name + ".csr", *signer, "-extfile", "extensions",
            *(["-not_before", "200101000000Z", "-not_after", "210101000000Z"] if expired else ["-days", "2"]), "-out", name + ".pem")
    if leaf and name != "missing":
        with open(name + ".pem", "ab") as chain:
            chain.write(Path(issuer + ".pem").read_bytes())


def serve(raw, mode, port):
    raw.settimeout(3)
    if mode in ("plain", "stall", "cancel"):
        assert raw.recv(4096).startswith(b"\x16\x03"), "expected a TLS ClientHello"
        if mode == "plain":
            raw.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
        try:
            assert not raw.recv(4096), "unexpected application data"
        except ConnectionResetError:
            pass
        return
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    cert = mode if mode in ("expired", "missing") else "leaf"
    ctx.load_cert_chain(cert + ".pem", cert + ".key")
    names = []
    ctx.set_servername_callback(lambda sock, name, context: names.append(name))
    try:
        peer = ctx.wrap_socket(raw, server_side=True)
    except ssl.SSLError as err:
        assert mode in ("wrong", "unknown", "expired", "missing"), err
        assert "ALERT" in err.reason, err
        assert names == ["wrong.test" if mode == "wrong" else "upstream.test"]
        return
    with peer:
        assert mode not in ("wrong", "unknown", "expired", "missing")
        assert names == ["upstream.test"]
        if mode == "write":
            time.sleep(0.75)  # Never drain the 8 MiB upload.
            return
        request = b""
        while not request.endswith(b"\r\n\r\n{}"):
            chunk = peer.recv(4096)
            assert chunk and len(request) < 8192
            request += chunk
        assert request.startswith(b"POST /orders HTTP/1.1\r\n")
        assert f"host: upstream.test:{port}".encode() in request.lower().split(b"\r\n")
        if mode in ("read", "cancel-read"):
            assert peer.recv(1) == b""
        elif mode == "drip":
            for b in b"HTTP/1.1 200 OK\r\n":
                try:
                    peer.sendall(bytes([b]))
                except OSError:
                    break
                time.sleep(0.12)
        elif mode in ("success", "ipv6"):
            peer.sendall(b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\n"
                         b"Transfer-Encoding: chunked\r\n\r\n4\r\ndone\r\n0\r\n\r\n")
            assert peer.recv(1) == b""
        else:
            peer.sendall(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\ndone")
            if mode == "eof":
                try:
                    peer.unwrap().close()
                except ssl.SSLEOFError:
                    pass  # Client consumes close_notify then closes its socket.


def check(binary, mode):
    family, ip = ((socket.AF_INET6, "::1") if mode == "ipv6"
                  else (socket.AF_INET, "127.0.0.1"))
    pending = mode in ("connect", "cancel-connect")
    with ExitStack() as stack:
        try:
            listener = stack.enter_context(socket.socket(family))
            listener.bind((ip, 0))
        except OSError as err:
            if mode == "ipv6" and err.errno in (errno.EAFNOSUPPORT, errno.EADDRNOTAVAIL):
                print("ipv6 unavailable on this host", flush=True)
                return
            raise
        listener.settimeout(3)
        port = listener.getsockname()[1]
        if pending:
            # Linux accepts one queued connection with backlog zero. Hold it
            # until the client exits, so the next TCP handshake cannot finish.
            listener.listen(0)
            filler = stack.enter_context(socket.create_connection((ip, port), timeout=3))
        else:
            listener.listen()
        ca = "other.pem" if mode == "unknown" else "root.pem"
        with subprocess.Popen([binary, ca, str(port), mode]) as proc:
            try:
                if not pending and mode != "precancel":
                    with listener.accept()[0] as raw:
                        serve(raw, mode, port)
                assert proc.wait(timeout=3) == 0, mode
                if pending:
                    queued, address = listener.accept()
                    with queued:
                        assert address == filler.getsockname()
                listener.setblocking(False)
                try:
                    listener.accept()[0].close()
                    raise AssertionError("unexpected connection or retry")
                except BlockingIOError:
                    pass
            finally:
                if proc.poll() is None:
                    proc.kill()
        print(mode, "passed", flush=True)


binary = Path(sys.argv[1]).resolve()
with tempfile.TemporaryDirectory() as tmp:
    os.chdir(tmp)
    issue("root")
    issue("other")
    issue("intermediate", "root")
    for leaf in ("leaf", "expired", "missing"):
        issue(leaf, "intermediate", True, leaf == "expired")
    for case in ("success", "ipv6", "connect", "cancel-connect", "wrong", "unknown", "expired", "missing", "plain",
                 "precancel", "cancel", "cancel-read", "stall", "read", "write",
                 "drip", "eof", "truncated"):
        check(binary, case)
