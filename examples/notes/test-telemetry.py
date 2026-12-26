"""Run against a migrated disposable Notes database with port 8080 free."""
import http.client
import json
import subprocess
import sys
import tempfile
from contextlib import contextmanager

PARENT = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01"


@contextmanager
def app(sink, *args):
    server = subprocess.Popen([sys.argv[1], *args], stdout=subprocess.PIPE, stderr=sink)
    try:
        assert b"Ready" in server.stdout.readline()
        yield
    finally:
        server.terminate()
        server.wait(timeout=5)


def request(method, path, status=200, body=None, trace=PARENT):
    conn = http.client.HTTPConnection("127.0.0.1", 8080, timeout=5)
    try:
        conn.request(method, path, body, {"traceparent": trace, "X-Request-ID": "SECRET"})
        response = conn.getresponse()
        data = response.read().decode()
        assert response.status == status, (path, response.status)
        return data
    finally:
        conn.close()


def check():
    with tempfile.TemporaryFile() as sink:
        with app(sink):
            request("GET", "/metrics", 404)
        with app(sink, "--telemetry"):
            ids = [request("POST", "/notes", 201, "SECRET") for _ in range(64)]
            assert len(set(ids)) == 64
            for key in ids:
                assert request("GET", "/notes/" + key) == "SECRET"
            request("GET", "/notes?history=SECRET", 400, trace=PARENT[:-1] + "0")
            metrics = request("GET", "/metrics")
            counts = [line for line in metrics.splitlines()
                      if line.startswith('pack_http_server_duration_microseconds_count{method="GET"')]
            assert counts == [
                'pack_http_server_duration_microseconds_count{method="GET",route="/notes/:id",status="2xx"} 64',
                'pack_http_server_duration_microseconds_count{method="GET",route="/notes",status="4xx"} 1',
            ]
        sink.seek(0)
        raw = sink.read().decode()
        assert "SECRET" not in raw + metrics and PARENT.split("-")[1] not in metrics
        spans = [json.loads(line) for line in raw.splitlines()]
        assert all(s["trace_id"] == PARENT.split("-")[1] for s in spans)
        http = [s for s in spans if s["message"] == "http.span"]
        assert len(http) == 128
        assert all(s["parent_span_id"] == PARENT.split("-")[2] for s in http)
        reads = {s["span_id"] for s in http if s["route"] == "/notes/:id"}
        children = [s for s in spans if s.get("operation") == "Select"]
        assert len(reads) == 64 and reads == {s["parent_span_id"] for s in children}

    with open("/dev/full", "wb") as broken, app(broken, "--telemetry"):
        key = request("POST", "/notes", 201, "one write")
        assert request("GET", "/notes/" + key) == "one write"
        assert "pack_counter_log_errors_total " in request("GET", "/metrics")


if __name__ == "__main__":
    check()
