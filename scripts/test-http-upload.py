#!/usr/bin/env python3
"""One connection, pipelined synthetic multipart requests to the actual executable."""
from pathlib import Path
import runpy
import sys

helpers = runpy.run_path(str(Path(__file__).with_name("test-http-serving.py")))
request, response = helpers["request"], helpers["response"]
media = b'Content-Type: multipart/form-data; boundary="demo"\r\n'
kind = b'--demo\r\nContent-Disposition: form-data; name="kind"\r\n\r\nsample\r\n'
file = (b'--demo\r\nContent-Disposition: form-data; name="file"; filename="a.bin"\r\n'
        b'Content-Type: application/octet-stream\r\n\r\n')
end = b"\r\n--demo--\r\n"
binary = b"\x00\xff\r\n--demoX\r\n"
valid = kind + file + binary + end
reject = b"upload rejected"


def check(binary_path):
    cases = [
        (media, valid[:-5], 400, reject),
        (media, kind + file + b"x" * 513 + end, 413, reject),
        (media, b"x" * 1025, 413, reject),
        (media + media, valid, 415, reject),
        (media + b"Content-Encoding: gzip\r\n", valid, 415, reject),
        (media, valid.replace(b"sample", b"other"), 422, b"expected kind=sample and file"),
        (media, valid, 200, b"%d bytes" % len(binary)),
    ]
    with helpers["service"](binary_path) as (process, address):
        with helpers["connect"](address) as (sock, reader):
            wire = request(b"GET", b"/upload") + request(b"GET", b"/missing")
            for i, (headers, body, _, _) in enumerate(cases):
                wire += request(b"POST", b"/upload", body, i == len(cases)-1, headers)
            sock.sendall(wire)
            response(reader, 405, b"", allow=b"POST")
            response(reader, 404, b"")
            for _, _, status, expected in cases:
                response(reader, status, expected)
            assert reader.read(1) == b""
        helpers["stopped"](process, "")


if __name__ == "__main__":
    check(sys.argv[1])
