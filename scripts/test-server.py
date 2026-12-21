#!/usr/bin/env python3
"""Check the disposable note service over its loopback HTTP socket."""

import argparse
from contextlib import contextmanager
import socket
import time
from uuid import UUID


ADDRESS = ("127.0.0.1", 8080)
FIRST_NOTE = b"Ada's note; $1"
SECOND_NOTE = b"x" * 256


@contextmanager
def connect():
    with socket.create_connection(ADDRESS, timeout=5) as sock:
        with sock.makefile("rb") as reader:
            yield sock, reader


def request(method, path, body=None, close=False):
    head = b"%s %s HTTP/1.1\r\nHost: localhost\r\n" % (method, path)
    if body is not None:
        head += b"Content-Length: %d\r\n" % len(body)
    if close:
        head += b"Connection: close\r\n"
    return head + b"\r\n" + (body or b"")


def response(reader, expected, head_only=False):
    line = reader.readline(1024)
    parts = line.rstrip(b"\r\n").split(b" ", 2)
    assert line.endswith(b"\r\n") and len(parts) == 3 and parts[0] == b"HTTP/1.1", line
    assert parts[1] == str(expected).encode("ascii"), (expected, line)

    headers = {}
    for _ in range(20):
        line = reader.readline(1024)
        if line == b"\r\n":
            break
        assert line.endswith(b"\r\n"), line
        name, separator, value = line[:-2].partition(b":")
        name = name.lower()
        assert separator and name not in headers, line
        headers[name] = value.strip()
    else:
        raise AssertionError("response exceeded the expected header count")

    length = headers[b"content-length"]
    assert length.isdigit() and int(length) <= 10 * (19 + 1 + 256 + 1), length
    assert headers[b"x-content-type-options"] == b"nosniff", headers
    assert headers[b"content-type"] in (
        b"application/octet-stream",
        b"text/plain; charset=utf-8",
    ), headers
    if head_only:
        return headers, b""
    body = reader.read(int(length))
    assert len(body) == int(length), (length, body)
    return headers, body


def expect_closed(reader):
    assert reader.read(1) == b"", "server sent extra bytes before closing"


def call(method, path, expected, body=None):
    with connect() as (sock, reader):
        sock.sendall(request(method, path, body, close=True))
        headers, result = response(reader, expected)
        assert headers[b"connection"] == b"close"
        expect_closed(reader)
        return result


def reject(wire, expected):
    with connect() as (sock, reader):
        sock.sendall(wire)
        headers, _ = response(reader, expected)
        assert headers[b"connection"] == b"close"
        expect_closed(reader)


def create_first_note():
    with connect() as (sock, reader):
        wire = request(b"POST", b"/notes", FIRST_NOTE)
        head_end = len(wire) - len(FIRST_NOTE)
        fragments = (
            wire[:15],
            wire[15 : head_end - 1],
            wire[head_end - 1 : head_end + 5],
            wire[head_end + 5 :],
        )
        for fragment in fragments:
            sock.sendall(fragment)
            time.sleep(0.01)
        _, identifier = response(reader, 201)
        assert identifier == b"1", identifier
        print("POST /notes       201 Created, assigned id 1")

        # These requests share a connection, while the socket reads each
        # framed response separately and skips the HEAD representation bytes.
        sock.sendall(
            request(b"HEAD", b"/notes/1")
            + request(b"GET", b"/notes/1")
            + request(b"GET", b"/notes/999", close=True)
        )
        headers, body = response(reader, 200, head_only=True)
        assert headers[b"content-length"] == str(len(FIRST_NOTE)).encode("ascii")
        assert body == b""
        assert response(reader, 200)[1] == FIRST_NOTE
        print("GET  /notes/1     200 OK, stored text matched exactly")
        headers, _ = response(reader, 404)
        print("GET  /notes/999   404 Not Found on the same connection")
        assert headers[b"connection"] == b"close"
        expect_closed(reader)


def check_partial_eof():
    with connect() as (sock, reader):
        sock.sendall(
            b"POST /notes HTTP/1.1\r\nHost: localhost\r\nContent-Length: 5\r\n\r\nab"
        )
        sock.shutdown(socket.SHUT_WR)
        headers, body = response(reader, 400)
        assert headers[b"connection"] == b"close" and not body
        expect_closed(reader)


def check_request_budget():
    with connect() as (sock, reader):
        sock.sendall(request(b"GET", b"/notes/1") * 16)
        for _ in range(16):
            assert response(reader, 200)[1] == FIRST_NOTE
        expect_closed(reader)


def check_healthy():
    assert call(b"GET", b"/notes?history=summary", 200) == b""
    assert call(b"GET", b"/notes?history=recent", 200) == b""
    for bad in [b"note=1", b"before=1", b"note=0&before=1", b"note=1&before=2&before=1"]:
        call(b"GET", b"/notes?history=recent&" + bad, 400)
    call(b"GET", b"/notes?history=summary&note=1&before=1", 400)
    create_first_note()
    assert call(b"GET", b"/notes/1", 200) == FIRST_NOTE
    assert call(b"POST", b"/notes", 201, SECOND_NOTE) == b"2"
    assert call(b"GET", b"/notes/2", 200) == SECOND_NOTE

    for invalid in (b"", b"  ", b"a\x00", b"a\n", b"\x80"):
        call(b"POST", b"/notes", 400, invalid)
    call(b"PUT", b"/notes/1", 404)
    call(b"GET", b"/missing", 404)
    for path in (b"/notes", b"/notes/", b"/notes/1/", b"/notes/1/more",
                 b"/notes/1?x=1", b"/notes/%31"):
        call(b"GET", path, 404)
    # HEAD fallthrough must emit no bytes before the following GET response.
    with connect() as (sock, reader):
        sock.sendall(request(b"HEAD", b"/notes/999")
                     + request(b"HEAD", b"/missing")
                     + request(b"GET", b"/notes/1", close=True))
        assert response(reader, 404, head_only=True)[0][b"content-length"] == b"0"
        assert response(reader, 404, head_only=True)[0][b"content-length"] == b"0"
        assert response(reader, 200)[1] == FIRST_NOTE
        expect_closed(reader)

    reject(
        b"POST /notes HTTP/1.1\r\nHost: localhost\r\nContent-Length: 257\r\n\r\n",
        413,
    )
    reject(
        b"POST /notes HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\n\r\n",
        400,
    )
    reject(
        b"POST /notes HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\nContent-Length: 0\r\n\r\n",
        400,
    )
    reject(
        b"POST /notes HTTP/1.1\r\nHost: localhost\r\nExpect: 100-continue\r\nContent-Length: 1\r\n\r\n",
        417,
    )

    beginning = b"GET /notes/1 HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nX-Padding: "
    ending = b"\r\n\r\n"
    padding = b"z" * (8192 - len(beginning) - len(ending))
    with connect() as (sock, reader):
        sock.sendall(beginning + padding + ending)
        assert response(reader, 200)[1] == FIRST_NOTE
        expect_closed(reader)
    reject(beginning + padding + b"z" + ending[:-1], 431)

    for invalid_id in (b"0", b"01", b"-1", b"9223372036854775808"):
        call(b"GET", b"/notes/" + invalid_id, 404)
    check_partial_eof()
    call(b"GET", b"/notes/3", 404)
    check_request_budget()
    print("HTTP note service passed loopback acceptance checks.")


def check_revisions():
    for bad in [b"", b"after=1", b"history=", b"history=invalid", b"history=any&after=01",
                b"history=edited&history=any", b"history=any&after=1&after=2", b"history=any&x=y"]:
        call(b"GET", b"/notes?" + bad, 400)
    assert call(b"GET", b"/notes?history=any", 200) == b"1\n2\n"
    assert call(b"GET", b"/notes?history=edited", 200) == b""
    assert call(b"GET", b"/notes?history=missing", 200) == b""
    public = b"/notes/2/public-id"
    key = call(b"GET", public, 200)
    parsed = UUID(key.decode("ascii"))
    assert str(parsed).encode() == key and parsed.version == 4
    lookup = b"/notes/by-uuid/"
    assert call(b"GET", lookup + key.upper(), 200) == SECOND_NOTE
    assert call(b"GET", lookup + call(b"GET", b"/notes/1/public-id", 200), 200) == FIRST_NOTE
    call(b"GET", lookup + b"00000000-0000-0000-0000-000000000000", 404)
    call(b"GET", lookup + key.replace(b"-", b""), 404)
    call(b"GET", b"/notes/999/public-id", 404)
    with connect() as (sock, reader):
        sock.sendall(request(b"HEAD", lookup + key, close=True))
        headers, _ = response(reader, 200, head_only=True)
        assert int(headers[b"content-length"]) == len(SECOND_NOTE)
        expect_closed(reader)
    created = b"/notes/2/created-at"
    instant = b"2024-02-29T23:59:59.123456Z"
    assert call(b"GET", created, 200) == instant
    call(b"GET", b"/notes/999/created-at", 404)
    call(b"GET", b"/notes/02/created-at", 404)
    with connect() as (sock, reader):
        sock.sendall(request(b"HEAD", created, close=True))
        headers, _ = response(reader, 200, head_only=True)
        assert int(headers[b"content-length"]) == len(instant)
        expect_closed(reader)
    target = b"/notes/2?version=1"
    body = b"Ada's second draft; $1"
    call(b"PUT", b"/notes/999?version=1", 404, body)
    call(b"PUT", b"/notes/2?version=01", 400, body)
    call(b"PUT", target, 400, b"   ")
    assert call(b"PUT", target, 200, body) == b"2"
    call(b"PUT", target, 409, b"stale")
    assert call(b"GET", b"/notes/2", 200) == body
    assert call(b"GET", b"/notes/2/revisions", 200) == b"2 " + body + b"\n1 " + SECOND_NOTE + b"\n"
    assert call(b"GET", b"/notes/1/revisions", 200) == b"1 " + FIRST_NOTE + b"\n"
    call(b"GET", b"/notes/999/revisions", 404)

    # A full page of maximum-length edits must be bounded, ordered and scoped.
    entries = []
    for version in range(3, 13):
        target = f"/notes/2?version={version - 1}".encode()
        body = str(version).encode().ljust(256, b"x")
        assert call(b"PUT", target, 200, body) == str(version).encode()
        entries.insert(0, str(version).encode() + b" " + body + b"\n")
    assert call(b"GET", created, 200) == instant
    assert call(b"GET", public, 200) == key
    assert call(b"GET", lookup + key, 200) == body
    # Eleven edits must produce one matching note, with no body in the listing.
    assert call(b"GET", b"/notes?history=edited", 200) == b"2\n"
    assert call(b"GET", b"/notes?after=1&history=any", 200) == b"2\n"
    assert call(b"GET", b"/notes?history=edited&after=2", 200) == b""
    with connect() as (sock, reader):
        sock.sendall(request(b"HEAD", b"/notes?history=edited", close=True))
        headers, _ = response(reader, 200, head_only=True)
        assert int(headers[b"content-length"]) == 2
        expect_closed(reader)
    # The first revision has fallen off the ten-entry history page.
    compare = b"/notes/2/compare"
    pair = b"1 " + SECOND_NOTE + b"\n12 " + body + b"\n"
    assert call(b"GET", compare + b"?from=1&to=12", 200) == pair
    assert call(b"GET", compare + b"?to=2&from=12", 200) == b"12 " + body + b"\n2 Ada's second draft; $1\n"
    assert call(b"GET", compare + b"?from=1&to=1", 200) == (b"1 " + SECOND_NOTE + b"\n") * 2
    assert call(b"GET", compare + b"?from=99&to=12", 200) == b"99\n12 " + body + b"\n"
    assert call(b"GET", compare + b"?from=12&to=99", 200) == b"12 " + body + b"\n99\n"
    call(b"GET", b"/notes/999/compare?from=1&to=12", 404)
    for bad in [b"", b"?from=1", b"?from=01&to=2", b"?to=0&from=1",
                b"?from=1&to=2&to=3", b"?from=1&to=2&extra=1"]:
        call(b"GET", compare + bad, 400)
    with connect() as (sock, reader):
        sock.sendall(request(b"HEAD", compare + b"?from=1&to=12", close=True))
        headers, _ = response(reader, 200, head_only=True)
        assert int(headers[b"content-length"]) == len(pair)
        expect_closed(reader)
    recent = b"/notes?history=recent"
    assert call(b"GET", recent, 200) == b"1 1\n2 12 11\n"
    assert call(b"GET", recent + b"&after=1", 200) == b"2 12 11\n"
    for version in range(11, 0, -2):
        target = recent + f"&note=2&before={version}".encode()
        tail = f" {version - 1} {version - 2}" if version > 1 else ""
        assert call(b"GET", target, 200) == f"1 1\n2{tail}\n".encode()
    summary = b"1 1 1\n2 12 12\n"
    assert call(b"GET", b"/notes?history=summary", 200) == summary
    assert call(b"GET", b"/notes?after=1&history=summary", 200) == b"2 12 12\n"
    assert call(b"GET", b"/notes?history=summary&after=2", 200) == b""
    call(b"GET", b"/notes?history=summary&after=0", 400)
    with connect() as (sock, reader):
        sock.sendall(request(b"HEAD", b"/notes?history=summary", close=True))
        headers, _ = response(reader, 200, head_only=True)
        assert int(headers[b"content-length"]) == len(summary)
        expect_closed(reader)
    expected = b"".join(entries)
    assert call(b"GET", b"/notes/2/revisions", 200) == expected
    with connect() as (sock, reader):
        sock.sendall(request(b"HEAD", b"/notes/2/revisions", close=True))
        headers, _ = response(reader, 200, head_only=True)
        assert int(headers[b"content-length"]) == len(expected)
        expect_closed(reader)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--offline-db", action="store_true")
    parser.add_argument("--rewritten-note", action="store_true")
    parser.add_argument("--failed-edit", action="store_true")
    parser.add_argument("--revisions", action="store_true")
    parser.add_argument("--empty-history", type=int)
    args = parser.parse_args()
    if args.failed_edit:
        call(b"PUT", b"/notes/2?version=1", 500, b"uncommitted")
        assert call(b"GET", b"/notes/2", 200) == SECOND_NOTE
        assert call(b"GET", b"/notes/2/revisions", 200) == b"1 " + SECOND_NOTE + b"\n"
    elif args.empty_history is not None:
        call(b"GET", b"/notes/1", 500)
        assert call(b"GET", b"/notes/1/revisions", 200) == b"1 " + FIRST_NOTE + b"\n"
        assert call(b"GET", b"/notes?history=summary", 200) == (
            b"1 1 1\n2 12 12\n" + f"{args.empty_history} 0 -\n".encode()
        )
        assert call(b"GET", b"/notes?history=recent", 200) == (
            b"1 1\n2 12 11\n" + f"{args.empty_history}\n".encode()
        )
        target = f"/notes/{args.empty_history}/compare?from=1&to=2".encode()
        assert call(b"GET", target, 200) == b"1\n2\n"
        assert call(b"GET", b"/notes/1/compare?from=2&to=1", 200) == b"2\n1 " + FIRST_NOTE + b"\n"
        target = f"/notes/{args.empty_history}/revisions".encode()
        assert call(b"GET", target, 200) == b""
        assert call(b"GET", b"/notes?history=missing", 200) == f"{args.empty_history}\n".encode()
        assert call(b"GET", b"/notes?history=any", 200) == b"1\n2\n"
        print("A note without revisions appeared only in the missing history filter.")
    elif args.revisions:
        check_revisions()
    elif args.rewritten_note:
        call(b"POST", b"/notes", 500, b"original")
        assert call(b"GET", b"/notes/1", 200) == FIRST_NOTE
    elif args.offline_db:
        call(b"GET", b"/notes/1", 500)
        call(b"GET", b"/notes?history=missing", 500)
        call(b"GET", b"/notes?history=summary", 500)
        call(b"GET", b"/notes?history=recent", 500)
        call(b"GET", b"/notes/1/compare?from=1&to=2", 500)
        print("Unavailable database returned a framed 500 response.")
    else:
        check_healthy()


if __name__ == "__main__":
    main()
