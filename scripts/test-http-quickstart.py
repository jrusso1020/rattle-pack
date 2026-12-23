#!/usr/bin/env python3
"""Exercise the complete small-app quickstart through its real executable."""
from pathlib import Path
import argparse
import runpy
import socket
import http.client
import json

helpers = runpy.run_path(str(Path(__file__).with_name("test-http-serving.py")))
request, response = helpers["request"], helpers["response"]
service, connect, stopped = helpers["service"], helpers["connect"], helpers["stopped"]


def check_headers(binary):
    with service(binary) as (process, address):
        client = http.client.HTTPConnection(*address, timeout=3)
        def exchange(method, fields, status, cors=False):
            client.putrequest(method, "/private")
            for name, value in fields:
                client.putheader(name, value)
            client.endheaders()
            result = client.getresponse()
            assert result.status == status
            result.read()
            assert result.getheader("Access-Control-Allow-Origin") == ("https://client.example" if cors else None)
            assert result.getheader("Access-Control-Allow-Credentials") is None
            assert "Origin" in result.getheader("Vary", "")
            return result
        exchange("GET", [], 401)
        exchange("GET", [("authorization", "Bearer synthetic-demo")], 200)
        exchange("GET", [("Authorization", "Bearer synthetic-demo"), ("AUTHORIZATION", "Bearer synthetic-demo")], 401)
        exchange("GET", [("Origin", "https://client.example"), ("Authorization", "Bearer synthetic-demo")], 200, True)
        exchange("GET", [("Origin", "https://denied.example")], 403)
        exchange("GET", [("Origin", "https://client.example"), ("Origin", "https://client.example")], 403)
        result = exchange("OPTIONS", [("Origin", "https://client.example"), ("Access-Control-Request-Method", "GET"), ("Access-Control-Request-Headers", "authorization")], 200, True)
        assert result.getheader("Access-Control-Allow-Methods") == "GET"
        assert result.getheader("Access-Control-Allow-Headers") == "Authorization"
        exchange("OPTIONS", [("Origin", "https://client.example"), ("Access-Control-Request-Method", "DELETE")], 403)
        client.request("POST", "/stop")
        result = client.getresponse()
        assert result.status == 200
        result.read()
        client.close()
        output, error = process.communicate(timeout=5)
        assert process.returncode == 0, error
        assert "synthetic-demo" not in output + error
    print("Header policies passed: duplicate authorization, allowlisted CORS/preflight, no credential output.")


def check_inputs(binary):
    with service(binary) as (process, address):
        client = http.client.HTTPConnection(*address, timeout=3)
        def exchange(method, path, body, fields, status, expected):
            client.request(method, path, body, fields)
            result = client.getresponse()
            assert result.status == status, (result.status, path)
            assert result.read() == expected
        exchange("GET", "/search?q=one+two&q=%E2%98%83&q=%2526&q&q=", None, {}, 200, "one two|☃|%26|<missing>|".encode())
        exchange("GET", "/search?q=&q=two", None, {}, 200, b"|two")
        exchange("GET", "/search?q=%FF", None, {}, 400, b"invalid query")
        exchange("GET", "/search?" + "a&" * 8, None, {}, 400, b"invalid query")
        for body, fields, status, expected in [
            (b'{"count":3}', {}, 415, b"invalid JSON input"),
            (b'{"count":3}', {"Content-Type":"application/json; charset=utf-8"}, 200, b'{"count":3}'),
            (b'{"count":', {"Content-Type":"application/json"}, 400, b"invalid JSON input"),
            (b'{"count":"3"}', {"Content-Type":"application/json"}, 422, b"invalid JSON input"),
            (b'{"count":101}', {"Content-Type":"application/json"}, 422, b"invalid JSON input"),
            (b'{"count":1,"count":2}', {"Content-Type":"application/json"}, 422, b"invalid JSON input"),
            (b' ' * 129, {"Content-Type":"application/json"}, 413, b"invalid JSON input"),
        ]:
            exchange("POST", "/count", body, fields, status, expected)
        exchange("POST", "/stop", None, {}, 200, b"stopping")
        client.close()
        output, error = process.communicate(timeout=5)
        assert process.returncode == 0, (output, error)
    print("Input acceptance passed: decoded queries, typed existing JSON, media/syntax/schema/body-cap errors and valid input.")


def check_service(binary):
    with service(binary, "concurrent") as (process, address):
        client = http.client.HTTPConnection(*address, timeout=3)
        ids = []
        for method, path, body, fields, expected in [
            ("GET", "/health", None, {"X-Request-Id":"synthetic-client"}, b'{"ok":true}'),
            ("POST", "/count", b'{"count":7}', {"Content-Type":"application/json"}, b'{"count":7}'),
            ("GET", "/search?q=one+two&q=", None, {}, b"one two|"),
            ("POST", "/stop", None, {}, b"stopping"),
        ]:
            client.request(method, path, body, fields)
            result = client.getresponse()
            assert result.status == 200
            ids.append(int(result.getheader("X-Request-Id")))
            assert result.read() == expected
        client.close()
        output, error = process.communicate(timeout=5)
        assert process.returncode == 0, error
        records = [json.loads(line) for line in output.splitlines() if line.startswith("{")]
        assert sorted(record["request_id"] for record in records) == sorted(ids)
        assert len(set(ids)) == 4 and all(not record["failed"] for record in records)
        assert "Logs dropped=0" in output
        assert "synthetic-client" not in output + error
    with service(binary, "concurrent") as (process, address):
        with connect(address) as (_, reader):
            assert reader.read(1) == b"", "two-second request deadline did not close idle client"
        client = http.client.HTTPConnection(*address, timeout=3)
        client.request("GET", "/health")
        result = client.getresponse()
        assert result.status == 200
        result.read()
        client.request("POST", "/stop")
        result = client.getresponse()
        assert result.status == 200
        result.read()
        client.close()
        output, error = process.communicate(timeout=5)
        assert process.returncode == 0, error
        assert "connections=2 requests=2 io_failures=1" in output, output
    with service(binary, "concurrent") as (process, address):
        ids = []
        for _ in range(16):
            client = http.client.HTTPConnection(*address, timeout=3)
            for _ in range(16):
                client.request("GET", "/health")
                result = client.getresponse()
                assert result.status == 200
                ids.append(int(result.getheader("X-Request-Id")))
                result.read()
            client.close()
        output, error = process.communicate(timeout=5)
        assert process.returncode == 0, error
        lines = [line for line in output.splitlines() if line.startswith("{")]
        dropped = int(next(line.split("=")[1] for line in output.splitlines() if line.startswith("Logs dropped=")))
        assert dropped > 0 and len(lines) + dropped == 256
        assert sum(len(line.encode()) + 1 for line in lines) <= 8192
        assert sorted(ids) == list(range(1, 257))
        assert "ConnectionBudget connections=16 requests=256 io_failures=0" in output
    print("Service acceptance passed: concurrent typed API, server-generated log/header correlation, bounded logs and elapsed request deadline.")


def check(binary, mounted=False):
    with service(binary) as (process, address):
        if mounted:
            # One cross-package flow; exhaustive prefix/ordering cases belong to unit tests.
            with connect(address) as (sock, reader):
                sock.sendall(
                    request(b"GET", b"/api/v1/hello/%41da?view=short")
                    + request(b"HEAD", b"/api/v1/hello/Ada")
                    + request(b"POST", b"/api/v1/hello/Ada")
                    + request(b"GET", b"/api/v10/hello/Ada")
                    + request(b"POST", b"/api/v1/echo", b"sample")
                    + request(b"GET", b"/api/v1/query?view=short&view=full", close=True)
                )
                response(reader, 200, b"Hello, %41da!", content_type=b"text/plain; charset=utf-8")
                response(reader, 200, b"Hello, Ada!", head=True, content_type=b"text/plain; charset=utf-8")
                response(reader, 405, b"", allow=b"GET, HEAD")
                response(reader, 404, b"")
                response(reader, 200, b"sample", content_type=b"text/plain; charset=utf-8")
                response(reader, 200, b"view=short&view=full", close=True)
                assert reader.read(1) == b""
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
        expected = (
            "Stopped Shutdown connections=2 requests=18 middleware=18/18 errors=1 group=5/5"
            if mounted else
            "Stopped Shutdown connections=1 requests=12 middleware=12/12 errors=1 group=0/0"
        )
        stopped(process, expected)
        with socket.socket() as sock:
            sock.settimeout(1)
            assert sock.connect_ex(address) != 0
    print("Native quickstart passed: health JSON, named route, middleware, 404/405 Allow, HEAD pipeline, recovery and stop.")
    if mounted:
        print("Mounted consumer passed: raw named path/query, body, HEAD/Allow and scoped middleware 5/5.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary")
    parser.add_argument("--mounted", action="store_true", help="add the focused mounted-group consumer flow")
    args = parser.parse_args()
    check(args.binary, mounted=args.mounted)
    check_headers(args.binary)
    check_inputs(args.binary)
    check_service(args.binary)
