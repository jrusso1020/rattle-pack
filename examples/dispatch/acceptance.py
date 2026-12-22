"""Exercise the API from the same isolated loopback as the database."""

from datetime import datetime
from http.client import HTTPConnection
import socket
import sys
from uuid import UUID

from client import board, pages, request, ResponseError, seed, selected, unpack


PROJECTS = "/projects"
BOARD = "/projects/1/tickets"
WORKLOAD = "/projects/workload"
PREVIEW = "/projects/preview"
FIRST = BOARD + "/1"


def check_activity(event, version, status):
    stamp = event["occurred_at"]
    assert len(stamp) == 27
    datetime.strptime(stamp, "%Y-%m-%dT%H:%M:%S.%fZ")
    assert event == {"ticket_id": 1, "version": version, "status": status, "occurred_at": stamp}


def reject(code, path, fields=None, *, as_json=False):
    try:
        request(path, fields, as_json=as_json)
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


def project_ids(mode, after=None):
    filters = {"tickets": mode}
    if after is not None:
        return [p["id"] for p in request(f"/projects?tickets={mode}&after={after}")]
    return [p["id"] for p in pages(PROJECTS, filters=filters)]


def check_focus(other_path, archived):
    # Each project has one normal ticket in progress and one open high-priority ticket.
    working = request(BOARD + "/3/move", {"version": 1, "status": "doing"})
    scanning = request(f"{other_path}/{archived['id']}/move", {"version": 1, "status": "doing"})
    urgent = request(BOARD, {"title": "Secure dome", "priority": "high"})
    restore = request(other_path, {"title": "Restore plate", "priority": "high"})
    assert request(BOARD + "?view=focus") == [working, urgent]
    assert request(other_path + "?view=focus") == [scanning, restore]
    assert request(BOARD + "?view=focus&after=3") == [urgent]
    assert request(BOARD + "?view=focus&status=done") == []
    assert list(pages(BOARD, filters=selected("focus open high -- dome"))) == [urgent]
    inbox = list(pages("/tickets", filters=selected("focus"), inbox=True))
    assert [item["ticket"] for item in inbox] == [working, scanning, urgent, restore]
    assert [item["project"]["name"] for item in inbox] == ["Observatory", "Archive"] * 2
    assert request("/tickets?view=focus&priority=normal") == inbox[:2]
    for suffix in ["?view=", "?view=other", "?view=focus&view=focus"]:
        reject(400, BOARD + suffix)
    reject(400, PROJECTS + "?view=focus")
    other_id = archived["project_id"]
    assert project_ids("focus") == [1, other_id]
    first, second = request(PROJECTS)
    assert request(WORKLOAD) == [
        dict(first, focus_count=2, first_ticket_id=working["id"]),
        dict(second, focus_count=2, first_ticket_id=scanning["id"]),
    ]
    previews = [
        {"id": 1, "focus_ticket_ids": [working["id"], urgent["id"]]},
        {"id": other_id, "focus_ticket_ids": [scanning["id"], restore["id"]]},
    ]
    assert request(PREVIEW) == previews
    assert request(f"{PREVIEW}?project=1&after_ticket={working['id']}") == [
        dict(previews[0], focus_ticket_ids=[urgent["id"]]), previews[1]
    ]
    assert request(f"{PREVIEW}?after=1&project={other_id}&after_ticket={restore['id']}") == [
        dict(previews[1], focus_ticket_ids=[])
    ]
    assert project_ids("focus", after=1) == [other_id]
    assert project_ids("ever_done") == [1]
    assert project_ids("ever_done", after=1) == []
    print("Focus kept both branches within each board, excluded completed work and loaded both projects.")


def tour():
    assert request(PROJECTS) == []
    assert request(WORKLOAD) == []
    assert request(PREVIEW) == []
    for bad in ["?project=1", "?after_ticket=1", "?project=1&after_ticket=0",
                "?project=1&project=1&after_ticket=2", "?view=focus"]:
        reject(400, PREVIEW + bad)
    reject(400, WORKLOAD + "?project=1&after_ticket=2")
    for bad in ["?after=01", "?after=1&after=2", "?tickets=any", "?view=focus"]:
        reject(400, WORKLOAD + bad)
    assert request("/tickets") == []
    assert project_ids("none") == []
    assert seed() == 1
    assert project_ids("focus") == [1]
    for bad in ["?tickets=", "?tickets=other", "?tickets=none&tickets=any", "?tickets=any&after=01"]:
        reject(400, PROJECTS + bad)
    for path in [BOARD, "/tickets", FIRST, FIRST + "/history"]:
        reject(400, path + "?tickets=none")
    board(1)
    assert request(BOARD + "?status=doing&priority=high") == [request(FIRST)]
    assert request(BOARD + "?status=doing&priority=normal") == []
    for suffix in ["?status=bogus", "?priority=high&priority=normal", "?project_id=2", "?after=1&status="]:
        reject(400, BOARD + suffix)
    for suffix in ["?q=", "?q=+", "?q=a&q=b", "?q=%00", "?q=" + "x" * 129]:
        reject(400, BOARD + suffix)
    reject(400, PROJECTS + "?q=scope")
    reject(400, FIRST + "/history?q=scope")
    assert list(pages(BOARD, filters=selected("doing high -- aDA's $1"))) == [request(FIRST)]
    reject(400, PROJECTS + "?status=doing")
    reject(400, FIRST + "/history?priority=high")
    assert request(FIRST)["title"] == 'Calibrate "North" & check Ada\'s $1 sensor'
    current = request(FIRST)
    key = current["public_id"]
    assert str(UUID(key)) == key and UUID(key).version == 4
    lookup = BOARD + "/by-uuid/"
    assert request(lookup + key.upper()) == current
    reject(400, lookup + key.replace("-", ""))
    reject(400, lookup + key + "?after=1")
    reject(404, lookup + "00000000-0000-0000-0000-000000000000")
    reject(400, BOARD, {"title": "forged", "priority": "normal", "public_id": key})
    reject(400, FIRST + "/move", {"version": 2, "status": "done", "public_id": key})
    conn = HTTPConnection("127.0.0.1", 8080, timeout=5)
    try:
        conn.request("HEAD", lookup + key)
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
    reject(400, FIRST + "/move", {"version": 2, "status": "done", "occurred_at": "2000-01-01T00:00:00Z"})
    # JSON preserves scalar types. The rejected edit must leave version 2 usable.
    invalid = reject(400, FIRST + "/move", {"version": "2", "status": "done"}, as_json=True)
    assert invalid == {"errors": [{"field": "version", "code": "invalid_value"}]}
    saved = request(FIRST + "/move", {"version": 2, "status": "done"}, as_json=True)
    assert saved["version"] == 3 and saved["status"] == "done"
    assert saved["public_id"] == key and request(lookup + key) == saved
    events = request(FIRST + "/history")
    assert len(events) == 3
    assert request(FIRST + "/events/1") == {
        "event": events[0], "ticket": saved, "project": request(PROJECTS)[0],
    }
    reject(404, FIRST + "/events/4")
    reject(404, BOARD + "/999/events/1")
    reject(400, FIRST + "/events/01")
    reject(400, FIRST + "/events/1?after=2")
    for version, status in enumerate(["open", "doing", "done"], 1):
        check_activity(events[version - 1], version, status)
    assert unpack(request(FIRST + "/export", binary=True)) == events
    assert unpack(request(FIRST + "/export?after=2", binary=True)) == events[-1:]
    assert request(FIRST + "/history?after=3") == []
    assert request(FIRST + "/export?after=3", binary=True) == b""
    reject(404, BOARD + "/999/history?after=3")
    print("Ticket #1    open -> doing -> done    JSON and framed history agree.")
    errors = reject(400, BOARD, {"title": " ", "priority": "oops"})
    assert errors == {"errors": [{"field": "title", "code": "blank"},
                                  {"field": "priority", "code": "invalid_value"}]}
    for label, code in [("", "required"), (" ", "blank"), ("HIGH", "invalid_value"),
                        ("urgent!", "too_long"), ("hi\n", "invalid_text")]:
        assert reject(400, BOARD, {"title": "bad", "priority": label}) == {
            "errors": [{"field": "priority", "code": code}]}
    assert reject(400, FIRST + "/move", {"status": "Doing", "version": 3}) == {
        "errors": [{"field": "status", "code": "invalid_value"}]}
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
    assert project_ids("none") == [other]
    assert project_ids("any") == [1]
    assert project_ids("focus") == []
    # The first board has tickets outside focus. The second has no tickets at all.
    clear = [dict(p, focus_count=0, first_ticket_id=None) for p in request(PROJECTS)]
    assert request(PREVIEW) == [{"id": p["id"], "focus_ticket_ids": []} for p in clear]
    assert request(WORKLOAD) == clear
    assert request(WORKLOAD + "?after=1") == clear[1:]
    assert request(f"{WORKLOAD}?after={other}") == []
    assert request(other_path) == []
    reject(404, other_path + "/1")
    reject(404, other_path + "/by-uuid/" + key)
    reject(404, other_path + "/1/events/1")
    reject(404, other_path + "/1/history")
    reject(404, other_path + "/1/history?after=3")
    reject(404, other_path + "/1/export?after=3")
    reject(404, other_path + "/1/move", {"version": 3, "status": "open"})
    for i in range(9):
        request(BOARD, {"priority": "normal", "title": f"Inspection {i + 1}"})
    assert len(request(BOARD)) == 10
    tickets = list(pages(BOARD))
    assert [t["id"] for t in tickets] == list(range(1, 13))
    assert request(BOARD + "?after=12") == []
    assert request(other_path) == []
    archived = request(other_path, {"title": "Plate scans 50%_!\\A", "priority": "normal"})
    assert project_ids("any") == [1, other]
    assert project_ids("none") == []
    assert list(pages(BOARD, filters={"priority": "normal"})) == tickets[1:]
    assert list(pages(BOARD)) == tickets
    entries = list(pages("/tickets", inbox=True))
    assert [e["ticket"] for e in entries] == tickets + [archived]
    assert [e["project"]["name"] for e in entries] == ["Observatory"] * 12 + ["Archive"]
    assert all(e["project"]["id"] == e["ticket"]["project_id"] for e in entries)
    open_items = list(pages("/tickets", filters={"priority": "normal", "status": "open"}, inbox=True))
    assert [e["ticket"] for e in open_items] == tickets[2:] + [archived]
    assert request("/tickets?after=12&priority=normal") == entries[-1:]
    # The archive title lacks "i". Losing the filter after page one would include it.
    assert list(pages("/tickets", filters=selected("-- I"), inbox=True)) == entries[:-1]
    assert request(BOARD + "?q=plate") == []
    assert request(BOARD + "?q=inspecTION&after=10&status=open&priority=normal") == tickets[10:]
    assert request(BOARD + "?q=InspecTION&priority=high") == []
    for term in ["%", "_", "!", "\\", "50%_!\\a"]:
        assert list(pages("/tickets", filters=selected("-- " + term), inbox=True)) == entries[-1:]
    print("Title search preserved scope and paging. Wildcard characters matched literally.")
    print("Filtered 11 open tickets across two projects. Joined project names match each ticket on both pages.")
    check_focus(other_path, archived)
    bad_request(b"POST /projects HTTP/1.1\r\nHost: local\r\nContent-Length: 3\r\nContent-Length: 3\r\n\r\nabc")


def rollback():
    assert reject(500, FIRST + "/move", {"version": 3, "status": "open"}) == {"error": "storage_failure"}
    assert request(FIRST)["version"] == 3
    assert request(WORKLOAD)[0]["focus_count"] == 2
    reject(404, FIRST + "/events/4")
    assert len(request(FIRST + "/history")) == 3
    assert project_ids("ever_done") == [1]
    print("Forced the activity insert to fail. Both the ticket and history stayed at revision 3.")


def recovery():
    reopened = request(FIRST + "/move", {"version": 3, "status": "open"})
    assert reopened["version"] == 4 and reopened["status"] == "open"
    [event] = request(FIRST + "/history?after=3")
    check_activity(event, 4, "open")
    assert request(FIRST + "/events/4") == {
        "event": event, "ticket": reopened, "project": request(PROJECTS)[0],
    }
    previous = request(FIRST + "/events/3")
    assert previous["event"]["status"] == "done" and previous["ticket"] == reopened
    assert request(BOARD + "?view=focus")[0] == reopened
    assert request(WORKLOAD)[0] == dict(request(PROJECTS)[0], focus_count=3, first_ticket_id=1)
    assert project_ids("ever_done") == [1]
    ids = [t["id"] for t in request(BOARD + "?view=focus")]
    assert len(ids) == 3 and request(PREVIEW)[0]["focus_ticket_ids"] == ids[:2]
    assert request(f"{PREVIEW}?project=1&after_ticket={ids[1]}")[0]["focus_ticket_ids"] == ids[2:]
    print("Restored writes. Reopened ticket #1 at revision 4.")


def offline():
    assert reject(500, PROJECTS) == {"error": "storage_failure"}
    assert reject(500, PREVIEW) == {"error": "storage_failure"}
    assert reject(500, WORKLOAD) == {"error": "storage_failure"}
    assert reject(500, FIRST + "/events/1") == {"error": "storage_failure"}
    assert reject(500, PROJECTS + "?tickets=none") == {"error": "storage_failure"}
    print("Database offline. HTTP returned 500 without leaking driver details.")


if __name__ == "__main__":
    {"tour": tour, "rollback": rollback, "recovery": recovery, "offline": offline}[sys.argv[1]]()
