#!/usr/bin/env python3
"""Private loopback client agent; the outer harness owns disposable Docker/SQL."""
import concurrent.futures
import http.client
import json
import select
import socket
import subprocess
import sys

server = subprocess.Popen(["/tmp/stock-service"], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
pool = concurrent.futures.ThreadPoolExecutor(max_workers=4)
futures = {}
try:
    assert select.select([server.stdout], [], [], 20)[0], "startup timed out"
    ready = server.stdout.readline().strip()
    assert ready.startswith("Ready 127.0.0.1:"), (ready, server.stderr.read() if server.poll() is not None else "")
    address = ("127.0.0.1", int(ready.rsplit(":", 1)[1]))
    print(json.dumps({"ready": address}), flush=True)
    def request(command):
        body = command.get("body")
        if body is not None:
            body = body.encode()
        if command.get("pipeline"):
            sock = socket.create_connection(address, timeout=8)
            with sock:
                wire = b"POST /reservations HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: " + str(len(body)).encode() + b"\r\n\r\n" + body
                wire += b"GET /live HTTP/1.1\r\nHost: localhost\r\n\r\n"
                sock.sendall(wire)
                response = http.client.HTTPResponse(sock)
                response.begin()
                result = {"status": response.status, "body": response.read().decode(), "id": response.getheader("X-Request-Id")}
                assert sock.recv(1) == b"", "buffered request dispatched after stop"
                return result
        connection = http.client.HTTPConnection(*address, timeout=8)
        try:
            connection.request(command.get("method", "GET"), command.get("path", "/live"), body, command.get("headers", {}))
            response = connection.getresponse()
            return {"status": response.status, "body": response.read().decode(), "id": response.getheader("X-Request-Id")}
        finally:
            connection.close()
    for line in sys.stdin:
        command = json.loads(line)
        action = command["action"]
        if action == "call":
            result = request(command)
        elif action == "start":
            assert len(futures) < 4
            futures[command["key"]] = pool.submit(request, command)
            result = {"started": command["key"]}
        elif action == "done":
            result = {"done": futures[command["key"]].done()}
        elif action == "await":
            result = futures.pop(command["key"]).result(timeout=8)
        elif action == "closed":
            with socket.socket() as probe:
                probe.settimeout(0.2)
                result = {"closed": probe.connect_ex(address) != 0}
        elif action == "finish":
            output, error = server.communicate(timeout=8)
            result = {"exit": server.returncode, "output": output, "error": error}
        else:
            raise AssertionError("unknown client action")
        print(json.dumps(result), flush=True)
finally:
    if server.poll() is None:
        server.kill()
    server.wait(timeout=5)
    pool.shutdown(wait=True, cancel_futures=True)
