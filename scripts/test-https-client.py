"""Exercise an actual consumer with disposable OpenSSL credentials on loopback."""
from contextlib import ExitStack
from pathlib import Path
import errno
import os
import socket
import ssl
import struct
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


def receive(conn, size):
    data = bytearray()
    while len(data) < size:
        chunk = conn.recv(size - len(data))
        assert chunk, "truncated frame"
        data.extend(chunk)
    return bytes(data)


def client_hello(raw):
    # A TCP read can split even the record header. Consume exactly one
    # bounded handshake record, leaving any following bytes for the EOF check.
    kind, version, size = struct.unpack("!BHH", receive(raw, 5))
    assert kind == 22 and version in (0x0301, 0x0303), "expected TLS handshake"
    assert 4 <= size <= 16384, "invalid TLS record length"
    hello = receive(raw, size)
    assert hello[0] == 1 and hello[4:6] == b"\x03\x03", "expected ClientHello"
    assert int.from_bytes(hello[1:4], "big") == size - 4, "invalid ClientHello length"


# OpenSSL 3.5.5 can answer the HTTP status line with one fatal
# record_overflow alert. Other versions close without sending an alert.
OVERFLOW = bytes.fromhex("15 03 01 00 02 02 16")


def expect_close(raw, mode):
    try:
        first = raw.recv(1)
    except ConnectionResetError:
        return
    if first:
        assert mode == "plain" and first == OVERFLOW[:1], "unexpected application data"
        assert receive(raw, 6) == OVERFLOW[1:], "unexpected TLS record"
        try:
            assert not raw.recv(1), "unexpected data after fatal alert"
        except ConnectionResetError:
            pass


def check_alert_boundary():
    for mode, data, valid in [
        ("plain", OVERFLOW, True),
        ("plain", b"POST /orders HTTP/1.1", False),
        ("plain", OVERFLOW + b"POST /orders HTTP/1.1", False),
        ("plain", OVERFLOW[:-1], False),
        ("plain", OVERFLOW[:-1] + b"\x28", False),
        ("plain", OVERFLOW + OVERFLOW, False),
        ("plain", b"\x17" + OVERFLOW[1:], False),
        ("stall", OVERFLOW, False),
    ]:
        sender, reader = socket.socketpair()
        with sender, reader:
            sender.sendall(data)
            sender.shutdown(socket.SHUT_WR)
            try:
                expect_close(reader, mode)
            except AssertionError:
                assert not valid
            else:
                assert valid, "accepted unexpected bytes at handshake boundary"


def serve(raw, mode, port):
    raw.settimeout(3)
    if mode in ("plain", "stall", "cancel"):
        client_hello(raw)
        if mode == "plain":
            raw.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
        expect_close(raw, mode)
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


def resolve(stub, mode):
    with stub.accept()[0] as conn:
        conn.settimeout(3)

        size = int.from_bytes(receive(conn, 2), "big")
        assert 12 < size <= 271
        query = receive(conn, size)
        qtype = 28 if mode == "dns-aaaa" else 1
        host = b"wrong" if mode == "dns-wrong" else b"upstream"
        question = bytes([len(host)]) + host + b"\x04test\x00" + struct.pack("!HH", qtype, 1)
        assert query[2:] == struct.pack("!5H", 256, 1, 0, 0, 0) + question
        if mode in ("dns-stall", "dns-cancel", "dns-total"):
            # Leave the client part way through the frame prefix.
            conn.sendall(b"\x00")
            assert conn.recv(1) == b""
            return
        if mode == "dns-size":
            conn.sendall(struct.pack("!H", 4097))
            return
        ips = [socket.inet_aton("127.0.0.2"), socket.inet_aton("127.0.0.1")]
        if mode == "dns-denied":
            ips = ips[:1]
        elif mode == "dns-aaaa":
            ips = [socket.inet_pton(socket.AF_INET6, "::1")]
        elif mode == "dns-count":
            ips = [ips[1]] * 9
        ident = int.from_bytes(query[:2], "big") ^ int(mode == "dns-id")
        reply = struct.pack("!6H", ident, 0x8180, 1, len(ips), 0, 0) + question
        for i, ip in enumerate(ips):
            owner = 0xc00d if i == 1 and mode == "dns-owner" else 0xc00c
            reply += struct.pack("!HHHIH", owner, qtype, 1, 60, len(ip)) + ip
        conn.sendall(struct.pack("!H", len(reply)) + reply)


def check(binary, mode):
    family, ip = ((socket.AF_INET6, "::1") if mode in ("ipv6", "dns-aaaa")
                  else (socket.AF_INET, "127.0.0.1"))
    pending = mode in ("connect", "cancel-connect")
    with ExitStack() as stack:
        try:
            listener = stack.enter_context(socket.socket(family))
            listener.bind((ip, 0))
        except OSError as err:
            if mode in ("ipv6", "dns-aaaa") and err.errno in (errno.EAFNOSUPPORT, errno.EADDRNOTAVAIL):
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
        args = [binary, ca, str(port), mode]
        if mode.startswith("dns-"):
            stub = stack.enter_context(socket.socket())
            stub.bind(("127.0.0.1", 0))
            stub.listen()
            stub.settimeout(3)
            args.append(str(stub.getsockname()[1]))
        with subprocess.Popen(args) as proc:
            try:
                tls_mode = mode
                if mode.startswith("dns-"):
                    resolve(stub, mode)
                    tls_mode = {"dns-a": "success", "dns-aaaa": "ipv6",
                                "dns-wrong": "wrong"}.get(mode)
                if not pending and tls_mode and mode != "precancel":
                    with listener.accept()[0] as raw:
                        serve(raw, tls_mode, port)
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


check_alert_boundary()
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
                 "drip", "eof", "truncated", "dns-a", "dns-aaaa", "dns-wrong",
                 "dns-stall", "dns-cancel", "dns-total", "dns-size", "dns-count",
                 "dns-id", "dns-owner", "dns-denied"):
        check(binary, case)
