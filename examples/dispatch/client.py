"""A standard-library terminal client for the disposable Dispatch service."""

from http.client import HTTPConnection
import json
from urllib.parse import urlencode
from uuid import UUID


class ResponseError(Exception):
    def __init__(self, status, body):
        self.status = status
        self.body = body
        super().__init__(f"HTTP {status}  {body}")


def request(path, fields=None, *, binary=False, as_json=False):
    conn = HTTPConnection("127.0.0.1", 8080, timeout=8)
    try:
        method = "GET" if fields is None else "POST"
        body = None
        headers = {"Connection": "close"}
        if fields is not None:
            body = json.dumps(fields) if as_json else urlencode(fields)
            headers["Content-Type"] = "application/json" if as_json else "application/x-www-form-urlencoded"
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


def pages(path, key="id", *, filters=None, inbox=False):
    after = 0
    while True:
        query = dict(filters or {})
        if after:
            query["after"] = after
        page = request(path + ("?" + urlencode(query) if query else ""))
        for item in page:
            cursor = item["ticket"][key] if inbox else item[key]
            if cursor <= after:
                raise ValueError("invalid cursor order")
            after = cursor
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


def selected(args):
    filters = {}
    while parts := args.split(maxsplit=1):
        token = parts[0]
        args = parts[1] if len(parts) == 2 else ""
        if token == "--":
            if not args:
                raise ValueError("Enter a title search after --")
            filters["q"] = args
            break
        if token in ("open", "doing", "done"):
            key = "status"
        elif token in ("high", "normal"):
            key = "priority"
        elif token == "focus":
            key = "view"
        else:
            raise ValueError("Choose focus, open, doing, done, high, normal or -- TEXT")
        if key in filters:
            raise ValueError(f"Duplicate {key}")
        filters[key] = token
    return filters


def inbox(args):
    for entry in pages("/tickets", filters=selected(args), inbox=True):
        ticket = entry["ticket"]
        print(f'{entry["project"]["name"]}   {ticket["status"]}')
        display(ticket)


def board(project, args=""):
    tickets = list(pages(f"/projects/{project}/tickets", filters=selected(args)))
    label = "ticket" if len(tickets) == 1 else "tickets"
    print(f"\nProject {project}    {len(tickets)} {label}")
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


HELP = """projects [any|none|focus|ever_done]   list projects by ticket activity
workload                      show focus counts and first ticket per project
new NAME                      create and select a project
use PROJECT                   select a project
board [focus] [STATUS] [PRIORITY]   show the current project
inbox [focus] [STATUS] [PRIORITY]   list tickets across projects
  focus shows unfinished high-priority or in-progress tickets
  append -- TEXT to board or inbox to search ticket titles
add high|normal TITLE         create a ticket
move TICKET VERSION STATUS    open -> doing -> done -> open
show TICKET|UUID              show a ticket and its public UUID
event TICKET VERSION          compare a past event with the ticket now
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
                filters = {"tickets": args.strip()} if args.strip() else {}
                for p in pages("/projects", filters=filters):
                    print(p["id"], p["name"])
            elif verb == "workload" and not args:
                for p in pages("/projects/workload"):
                    first = p["first_ticket_id"]
                    label = f"first #{first}" if first is not None else "clear"
                    print(f'{p["name"]}   {p["focus_count"]} in focus   {label}')
            elif verb == "new":
                project = request("/projects", {"name": args})["id"]
                board(project)
            elif verb == "use":
                pid = int(args)
                board(pid)
                project = pid
            elif verb == "board":
                board(project, args)
            elif verb == "inbox":
                inbox(args)
            elif verb == "add":
                priority, _, title = args.partition(" ")
                display(request(path, {"priority": priority, "title": title}))
            elif verb == "move":
                ticket, version, status = args.split()
                display(request(f"{path}/{int(ticket)}/move", {"version": version, "status": status}))
                print(f"Moved to {status}")
            elif verb == "show":
                target = args if args.isdecimal() else f"by-uuid/{UUID(args)}"
                ticket = request(f"{path}/{target}")
                display(ticket)
                print(ticket["public_id"])
            elif verb == "event":
                ticket, version = args.split()
                detail = request(f"{path}/{int(ticket)}/events/{int(version)}")
                print(detail["project"]["name"])
                print(f'v{detail["event"]["version"]} {detail["event"]["status"]} -> now')
                display(detail["ticket"])
            elif verb == "history":
                url = f"{path}/{int(args)}/export"
                cursor = 0
                while True:
                    events = unpack(request(url if not cursor else f"{url}?after={cursor}", binary=True))
                    for event in events:
                        cursor = event["version"]
                        stamp = event["occurred_at"] or "time unknown"
                        print(f'  v{cursor}  {event["status"]}  {stamp}')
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
