"""Exercise the API from the same isolated loopback as the database."""

from http.client import HTTPConnection
import socket
import sys

from client import board, pages, request, ResponseError, seed, unpack


PROJECTS = "/projects"
BOARD = "/projects/1/tickets"
FIRST = BOARD + "/1"


def reject(code, path, fields=None):
    try:
        request(path, fields)
    except ResponseError as error:
        assert error.status == code, error
        return error.body
    raise AssertionError(f"expected HTTP {code} at {path}")


def bad_request(wire):
    with socket.create_connection(("127.0.0.1", 8080), timeout=5) as sock:
        sock.sendall(wire)
        with sock.makefile("rb") as reader:
            assert reader.readline().startswith(b"HTTP/1.1 400 ")
            assert b"Connection: close\r\n" in reader.read()


def tour():
    assert request(PROJECTS) == []
    assert request("/tickets") == []
    assert seed() == 1
    board(1)
    assert request(BOARD + "?status=doing&priority=high") == [request(FIRST)]
    assert request(BOARD + "?status=doing&priority=normal") == []
    for suffix in ["?status=bogus", "?priority=high&priority=normal", "?project_id=2", "?after=1&status="]:
        reject(400, BOARD + suffix)
    reject(400, PROJECTS + "?status=doing")
    reject(400, FIRST + "/history?priority=high")
    assert request(FIRST)["title"] == 'Calibrate "North" & check Ada\'s $1 sensor'
    conn = HTTPConnection("127.0.0.1", 8080, timeout=5)
    try:
        conn.request("HEAD", FIRST)
        head = conn.getresponse()
        assert head.status == 200 and head.read() == b""
        size = int(head.getheader("Content-Length"))
        first_socket = conn.sock
        conn.request("GET", FIRST)
        assert first_socket is not None and conn.sock is first_socket
        response = conn.getresponse()
        assert response.status == 200 and len(response.read()) == size
    finally:
        conn.close()
    conflict = reject(409, FIRST + "/move", {"version": 1, "status": "done"})
    assert conflict == {"error": "conflict"}
    reject(409, FIRST + "/move", {"version": 2, "status": "open"})
    assert request(FIRST)["version"] == 2
    print("\nRejected stale revision 1 and an invalid transition. Revision 2 is intact.")
    saved = request(FIRST + "/move", {"version": 2, "status": "done"})
    assert saved["version"] == 3 and saved["status"] == "done"
    events = request(FIRST + "/history")
    expected = [{"ticket_id": 1, "version": i, "status": status}
                for i, status in enumerate(["open", "doing", "done"], 1)]
    assert events == expected
    assert unpack(request(FIRST + "/export", binary=True)) == events
    assert unpack(request(FIRST + "/export?after=2", binary=True)) == events[-1:]
    print("Ticket #1    open -> doing -> done    JSON and framed history agree.")
    errors = reject(400, BOARD, {"title": " ", "priority": "oops"})
    assert errors == {"errors": [{"field": "title", "code": "blank"},
                                  {"field": "priority", "code": "invalid_value"}]}
    reject(400, BOARD, {"title": "bad", "priority": "high", "id": 4})
    reject(400, BOARD, {"title": "x" * 129, "priority": "high"})
    reject(400, BOARD, {"title": "line\nbreak", "priority": "high"})
    reject(400, BOARD + "?after=01")
    reject(400, FIRST + "/move", {"status": "open", "version": 0})
    duplicate = reject(409, PROJECTS, {"name": "Observatory"})
    assert duplicate == {"errors": [{"field": "name", "code": "taken"}]}
    reject(404, "/projects/999/tickets", {"title": "orphan", "priority": "normal"})
    other = request(PROJECTS, {"name": "Archive"})["id"]
    other_path = f"/projects/{other}/tickets"
    assert request(other_path) == []
    reject(404, other_path + "/1")
    reject(404, other_path + "/1/history")
    reject(404, other_path + "/1/move", {"version": 3, "status": "open"})
    for i in range(9):
        request(BOARD, {"priority": "normal", "title": f"Inspection {i + 1}"})
    assert len(request(BOARD)) == 10
    tickets = list(pages(BOARD))
    assert [t["id"] for t in tickets] == list(range(1, 13))
    assert request(BOARD + "?after=12") == []
    assert request(other_path) == []
    archived = request(other_path, {"title": "Index plate negatives", "priority": "normal"})
    assert list(pages(BOARD, filters={"priority": "normal"})) == tickets[1:]
    assert list(pages(BOARD)) == tickets
    entries = list(pages("/tickets", inbox=True))
    assert [e["ticket"] for e in entries] == tickets + [archived]
    assert [e["project"]["name"] for e in entries] == ["Observatory"] * 12 + ["Archive"]
    assert all(e["project"]["id"] == e["ticket"]["project_id"] for e in entries)
    open_items = list(pages("/tickets", filters={"priority": "normal", "status": "open"}, inbox=True))
    assert [e["ticket"] for e in open_items] == tickets[2:] + [archived]
    assert request("/tickets?after=12&priority=normal") == entries[-1:]
    print("Filtered 11 open tickets across two projects. Batched project names match each ticket on both pages.")
    bad_request(b"POST /projects HTTP/1.1\r\nHost: local\r\nContent-Length: 3\r\nContent-Length: 3\r\n\r\nabc")


def rollback():
    assert reject(500, FIRST + "/move", {"version": 3, "status": "open"}) == {"error": "storage_failure"}
    assert request(FIRST)["version"] == 3
    assert len(request(FIRST + "/history")) == 3
    print("Forced the activity insert to fail. Both the ticket and history stayed at revision 3.")


def recovery():
    reopened = request(FIRST + "/move", {"version": 3, "status": "open"})
    assert reopened["version"] == 4 and reopened["status"] == "open"
    assert request(FIRST + "/history?after=3") == [{"ticket_id": 1, "version": 4, "status": "open"}]
    print("Restored writes. Reopened ticket #1 at revision 4.")


def offline():
    assert reject(500, PROJECTS) == {"error": "storage_failure"}
    print("Database offline. HTTP returned 500 without leaking driver details.")


if __name__ == "__main__":
    {"tour": tour, "rollback": rollback, "recovery": recovery, "offline": offline}[sys.argv[1]]()
