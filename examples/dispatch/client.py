"""A standard-library terminal client for the disposable Dispatch service."""

from http.client import HTTPConnection
import json
from urllib.parse import urlencode


class ResponseError(Exception):
    def __init__(self, status, body):
        self.status = status
        self.body = body
        super().__init__(f"HTTP {status}  {body}")


def request(path, fields=None, *, binary=False):
    conn = HTTPConnection("127.0.0.1", 8080, timeout=8)
    try:
        method = "GET" if fields is None else "POST"
        body = None if fields is None else urlencode(fields)
        headers = {"Connection": "close"}
        if body is not None:
            headers["Content-Type"] = "application/x-www-form-urlencoded"
        conn.request(method, path, body, headers)
        response = conn.getresponse()
        raw = response.read()
        if response.status >= 400:
            raise ResponseError(response.status, json.loads(raw))
        media = "application/octet-stream" if binary else "application/json"
        if response.getheader("Content-Type") != media:
            raise ValueError("unexpected representation")
        return raw if binary else json.loads(raw)
    finally:
        conn.close()


def pages(path, key="id"):
    after = 0
    while True:
        page = request(path if not after else f"{path}?after={after}")
        for item in page:
            if item[key] <= after:
                raise ValueError("invalid cursor order")
            after = item[key]
            yield item
        if len(page) < 10:
            break


def unpack(data):
    """An independent decoder for the server's length-prefixed JSON export."""
    events = []
    while data:
        size = int.from_bytes(data[:4], "big")
        if not 1 <= size <= 128 or len(data) < size + 4:
            raise ValueError("incomplete activity frame")
        events.append(json.loads(data[4:4 + size]))
        data = data[4 + size:]
    return events


def display(ticket):
    flag = "!" if ticket["priority"] == "high" else " "
    print(f'  {flag} #{ticket["id"]:<3} v{ticket["version"]:<3} {ticket["title"]}')


def board(project):
    tickets = list(pages(f"/projects/{project}/tickets"))
    print(f"\nProject {project}    {len(tickets)} tickets")
    for status in ("open", "doing", "done"):
        group = [t for t in tickets if t["status"] == status]
        print(f"{status.upper():<8} {len(group)}")
        for ticket in group:
            display(ticket)


def seed():
    project = request("/projects", {"name": "Observatory"})
    path = f'/projects/{project["id"]}/tickets'
    tickets = []
    for title, priority in [
        ('Calibrate "North" & check Ada\'s $1 sensor', "high"),
        ("Repair dome shutter", "normal"),
        ("Publish observing schedule", "normal"),
    ]:
        tickets.append(request(path, {"title": title, "priority": priority}))
    request(f'{path}/{tickets[0]["id"]}/move', {"version": 1, "status": "doing"})
    request(f'{path}/{tickets[1]["id"]}/move', {"version": 1, "status": "doing"})
    request(f'{path}/{tickets[1]["id"]}/move', {"version": 2, "status": "done"})
    return project["id"]


HELP = """projects                      list projects
new NAME                      create and select a project
use PROJECT                   select a project
board                         group tickets by status
add high|normal TITLE         create a ticket
move TICKET VERSION STATUS    open -> doing -> done -> open
history TICKET                decode the framed activity log
help                          show this list
quit                          discard the session"""


def console():
    project = seed()
    print("Dispatch    disposable session    ! marks high priority")
    print(HELP)
    board(project)
    while True:
        try:
            line = input(f"dispatch [{project}] > ").strip()
            verb, _, args = line.partition(" ")
            path = f"/projects/{project}/tickets"
            if verb == "quit":
                break
            if verb == "projects":
                for p in pages("/projects"):
                    print(p["id"], p["name"])
            elif verb == "new":
                project = request("/projects", {"name": args})["id"]
                board(project)
            elif verb == "use":
                pid = int(args)
                board(pid)
                project = pid
            elif verb == "board":
                board(project)
            elif verb == "add":
                priority, _, title = args.partition(" ")
                display(request(path, {"priority": priority, "title": title}))
            elif verb == "move":
                ticket, version, status = args.split()
                display(request(f"{path}/{int(ticket)}/move", {"version": version, "status": status}))
                print(f"Moved to {status}")
            elif verb == "history":
                url = f"{path}/{int(args)}/export"
                cursor = 0
                while True:
                    events = unpack(request(url if not cursor else f"{url}?after={cursor}", binary=True))
                    for event in events:
                        cursor = event["version"]
                        print(f'  v{cursor}  {event["status"]}')
                    if len(events) < 10:
                        break
            else:
                print(HELP)
        except (EOFError, KeyboardInterrupt):
            break
        except (ValueError, ResponseError) as error:
            print(error)


if __name__ == "__main__":
    console()
