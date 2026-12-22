#!/usr/bin/env python3
"""Run the public DB-free serving example on disposable loopback with synthetic samples."""
import argparse
from contextlib import contextmanager
import select
import socket
import subprocess


def request(method, path, body=None, close=False, extra=b""):
    wire = method + b" " + path + b" HTTP/1.1\r\nHost: localhost\r\n" + extra
    if body is not None:
        wire += b"Content-Length: %d\r\n" % len(body)
    if close:
        wire += b"Connection: close\r\n"
    return wire + b"\r\n" + (body or b"")


def response(reader, status, expected, head=False, close=False, content_type=None, allow=None):
    line = reader.readline(1024)
    parts = line.rstrip(b"\r\n").split(b" ", 2)
    assert line.endswith(b"\r\n") and len(parts) == 3 and parts[0] == b"HTTP/1.1", line
    assert parts[1] == str(status).encode(), line
    headers = {}
    for _ in range(20):
        line = reader.readline(1024)
        if line == b"\r\n":
            break
        key, value = line.rstrip(b"\r\n").split(b":", 1)
        key = key.lower()
        assert key not in headers, line
        headers[key] = value.strip()
    else:
        raise AssertionError("too many response fields")
    assert headers[b"content-length"] == str(len(expected)).encode(), headers
    if content_type is not None:
        assert headers[b"content-type"] == content_type, headers
    if allow is not None:
        assert headers[b"allow"] == allow, headers
    if close:
        assert headers[b"connection"] == b"close", headers
    if not head:
        assert reader.read(len(expected)) == expected


@contextmanager
def service(binary, mode=None):
    process = subprocess.Popen([binary] + ([mode] if mode else []),
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    try:
        assert select.select([process.stdout], [], [], 30)[0], "startup timed out"
        ready = process.stdout.readline().strip()
        assert ready.startswith("Ready 127.0.0.1:"), ready
        port = int(ready.rsplit(":", 1)[1])
        yield process, ("127.0.0.1", port)
    finally:
        if process.poll() is None:
            process.kill()
        process.wait(timeout=5)
        process.stdout.close()
        process.stderr.close()


@contextmanager
def connect(address):
    with socket.create_connection(address, timeout=3) as sock:
        with sock.makefile("rb") as reader:
            yield sock, reader


def stopped(process, expected):
    output, error = process.communicate(timeout=5)
    assert process.returncode == 0, (process.returncode, error)
    assert expected in output, (expected, output, error)


def check(binary):
    with service(binary) as (process, address):
        # Two completed requests exhaust this connection's request budget.
        with connect(address) as (sock, reader):
            sock.sendall(request(b"HEAD", b"/hello") + request(b"GET", b"/hello"))
            response(reader, 200, b"hello", head=True)
            response(reader, 200, b"hello", close=True)
            assert reader.read(1) == b""
        with connect(address) as (sock, reader):
            sock.sendall(request(b"POST", b"/echo", b"sample", close=True))
            response(reader, 200, b"sample", close=True)
            assert reader.read(1) == b""
        # Both are ordinary requests exceeding this example's deliberately small caps.
        with connect(address) as (sock, reader):
            sock.sendall(request(b"POST", b"/echo", b"ninebytes"))
            response(reader, 413, b"", close=True)
            assert reader.read(1) == b""
        with connect(address) as (sock, reader):
            sock.sendall(request(b"GET", b"/hello", extra=b"X-Sample: " + b"a" * 100 + b"\r\n"))
            response(reader, 431, b"", close=True)
            assert reader.read(1) == b""
        with connect(address) as (sock, reader):
            sock.sendall(request(b"GET", b"/stop") + request(b"GET", b"/hello"))
            response(reader, 200, b"stopping", close=True)
            assert reader.read(1) == b""
        stopped(process, "Stopped Shutdown connections=5 requests=4")
        with socket.socket() as sock:
            sock.settimeout(1)
            assert sock.connect_ex(address) != 0, "listener remained open after shutdown"
    with service(binary, "budget") as (process, address):
        with connect(address) as (sock, reader):
            sock.sendall(request(b"GET", b"/hello", close=True))
            response(reader, 200, b"hello", close=True)
            assert reader.read(1) == b""
        stopped(process, "Stopped ConnectionBudget connections=1 requests=1")
    # The 3s client watchdog is below the server's 10s per-operation timeout.
    with service(binary, "deadline") as (process, address):
        with connect(address) as (_, reader):
            assert reader.read(1) == b"", "expected EOF without a timeout response"
        stopped(process, "Request timed out")
    print("Idle request deadline closed the connection.")
    print("Loopback serving passed: start/stop, GET/HEAD, pipelines, body/head/request/connection limits.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary")
    check(parser.parse_args().binary)
