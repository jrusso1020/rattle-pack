#!/usr/bin/env python3
"""Exercise the complete small-app quickstart through its real executable."""
from pathlib import Path
import argparse
import runpy
import socket

helpers = runpy.run_path(str(Path(__file__).with_name("test-http-serving.py")))
request, response = helpers["request"], helpers["response"]
service, connect, stopped = helpers["service"], helpers["connect"], helpers["stopped"]


def check(binary):
    with service(binary) as (process, address):
        with connect(address) as (sock, reader):
            sock.sendall(
                request(b"GET", b"/health")
                + request(b"HEAD", b"/hello/Ada")
                + request(b"GET", b"/hello/Ada?view=short")
                + request(b"GET", b"/missing")
                + request(b"POST", b"/health")
                + request(b"HEAD", b"/health")
                + request(b"POST", b"/echo", b"sample")
                + request(b"GET", b"/hello/")
                + request(b"GET", b"/hello/%41da")
                + request(b"HEAD", b"/echo")
                + request(b"GET", b"/error")
                + request(b"POST", b"/stop")
                + request(b"GET", b"/health")
            )
            response(reader, 200, b'{"ok":true}', content_type=b"application/json")
            response(reader, 200, b"Hello, Ada!", head=True, content_type=b"text/plain; charset=utf-8")
            response(reader, 200, b"Hello, Ada!", content_type=b"text/plain; charset=utf-8")
            response(reader, 404, b"")
            response(reader, 405, b"", allow=b"GET, HEAD")
            response(reader, 200, b'{"ok":true}', head=True, content_type=b"application/json")
            response(reader, 200, b"sample", content_type=b"text/plain; charset=utf-8")
            response(reader, 404, b"")
            response(reader, 200, b"Hello, %41da!", content_type=b"text/plain; charset=utf-8")
            response(reader, 405, b"", head=True, allow=b"POST")
            response(reader, 500, b"application error", content_type=b"text/plain; charset=utf-8")
            response(reader, 200, b"stopping", close=True)
            assert reader.read(1) == b""
        stopped(process, "Stopped Shutdown connections=1 requests=12 middleware=12/12 errors=1")
        with socket.socket() as sock:
            sock.settimeout(1)
            assert sock.connect_ex(address) != 0
    print("Native quickstart passed: health JSON, named route, middleware, 404/405 Allow, HEAD pipeline, recovery and stop.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary")
    check(parser.parse_args().binary)
