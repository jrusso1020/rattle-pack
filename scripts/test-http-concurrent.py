#!/usr/bin/env python3
"""Independent native clients: an active handler, useful second client, and drain."""
import argparse
from pathlib import Path
import runpy
import select
import socket
import time
h = runpy.run_path(str(Path(__file__).with_name("test-http-serving.py")))
service, connect, request, response, stopped = (h[k] for k in ("service", "connect", "request", "response", "stopped"))
def check(binary):
    with service(binary) as (process, address):
        with connect(address) as (slow, reader):
            slow.sendall(request(b"GET", b"/slow") + request(b"GET", b"/after"))
            assert select.select([process.stdout], [], [], 2)[0], "slow handler did not enter"
            assert process.stdout.readline().strip() == "Entered slow"
            started = time.monotonic()
            with connect(address) as (fast, quick):
                fast.sendall(request(b"GET", b"/fast", close=True))
                response(quick, 200, b"independent", close=True)
            assert time.monotonic() - started < 1, "second client waited for slow handler"
            with connect(address) as (stop, reply):
                stop.sendall(request(b"POST", b"/stop"))
                response(reply, 200, b"stopping", close=True)
            assert process.poll() is None, "server did not wait for active handler"
            until = time.monotonic() + 0.15
            while True:
                with socket.socket() as probe:
                    probe.settimeout(0.05)
                    closed = probe.connect_ex(address) != 0
                if closed:
                    break
                assert time.monotonic() < until, "listener stayed open while draining"
                time.sleep(0.005)
            response(reader, 200, b"drained", close=True)
            assert reader.read(1) == b"", "buffered request ran during shutdown"
        stopped(process, "Stopped Shutdown connections=3 requests=3 io_failures=0 contexts=2 after=0")
        with socket.socket() as probe:
            assert probe.connect_ex(address) != 0
    with service(binary, "budget") as (process, address):
        for _ in range(2):
            with connect(address) as (sock, reader):
                sock.sendall(request(b"GET", b"/fast", close=True))
                response(reader, 200, b"fast", close=True)
        stopped(process, "Stopped ConnectionBudget connections=2 requests=2 io_failures=0 contexts=2 after=0")
    with service(binary) as (process, address):
        with connect(address) as (idle, reader):
            idle.sendall(b"G")
            assert reader.read(1) == b"", "idle transport did not expire"
        with connect(address) as (sock, reader):
            sock.sendall(request(b"GET", b"/fast", close=True))
            response(reader, 200, b"fast", close=True)
        with connect(address) as (sock, reader):
            sock.sendall(request(b"POST", b"/stop"))
            response(reader, 200, b"stopping", close=True)
        stopped(process, "Stopped Shutdown connections=3 requests=2 io_failures=1 contexts=2 after=0")
    print("Concurrent acceptance passed: independent client, in-flight stop/drain, no buffered dispatch, owned contexts and global connection cap.")
if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary")
    check(parser.parse_args().binary)
