#!/usr/bin/env python3
"""Actual worker/HTTP/transaction acceptance against our disposable PostgreSQL."""
import json
import select
import subprocess
import sys
import time
from contextlib import contextmanager

client, db = sys.argv[1:]
def sql(statement, database="pack"):
    return subprocess.check_output(["docker", "exec", "-i", db, "psql", "-X", "-v", "ON_ERROR_STOP=1", "-At", "-U", "postgres", "-d", database, "-c", statement], text=True).strip()
def wait_for(predicate, label, seconds=1.7):
    until = time.monotonic() + seconds
    while not predicate():
        assert time.monotonic() < until, label
        time.sleep(0.02)
@contextmanager
def row_lock():
    process = subprocess.Popen(["docker", "exec", "-i", db, "psql", "-X", "-v", "ON_ERROR_STOP=1", "-Atq", "-U", "postgres", "-d", "pack"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    process.stdin.write("BEGIN; SELECT 'locked' FROM public.stock_service_stock WHERE id=1 FOR UPDATE;\n")
    process.stdin.flush()
    until = time.monotonic() + 5
    while True:
        assert select.select([process.stdout], [], [], max(0, until-time.monotonic()))[0], "admin lock timed out"
        if process.stdout.readline().strip() == "locked":
            break
    try:
        yield
    finally:
        process.stdin.write("ROLLBACK;\n\\q\n")
        process.stdin.flush()
        _, error = process.communicate(timeout=5)
        assert process.returncode == 0, error

def waiting():
    return int(sql("SELECT count(*) FROM pg_stat_activity WHERE usename='stock_service_app' AND wait_event_type='Lock'"))
def state():
    return sql("SELECT available, (SELECT count(*) FROM stock_service_reservations), (SELECT count(*) FROM stock_service_audit) FROM stock_service_stock WHERE id=1")
agent = subprocess.Popen(["docker", "exec", "-i", client, "python", "-u", "/tmp/client.py"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
ids = []
def read():
    assert select.select([agent.stdout], [], [], 20)[0], "client agent timed out"
    line = agent.stdout.readline()
    assert line, agent.stderr.read()
    return json.loads(line)
def rpc(action, **fields):
    agent.stdin.write(json.dumps({"action": action, **fields}) + "\n")
    agent.stdin.flush()
    result = read()
    if "id" in result:
        assert result["id"] is not None
        ids.append(int(result["id"]))
    return result
def call(path, status=200, method="GET", body=None, headers=None):
    result = rpc("call", path=path, method=method, body=body, headers=headers or {})
    assert result["status"] == status, result
    return json.loads(result["body"])
paused = False
try:
    assert "ready" in read()
    assert call("/live") == {"live": True}
    assert call("/ready") == {"ready": True}
    assert call("/inventory") == {"available": 100}
    call("/reservations", 415, "POST", '{"units":1}')
    call("/reservations", 400, "POST", '{"units":', {"Content-Type":"application/json"})
    call("/reservations", 422, "POST", '{"units":"1"}', {"Content-Type":"application/json"})
    call("/reservations", 422, "POST", '{"units":1,"units":2}', {"Content-Type":"application/json"})
    wait_for(lambda: sql("SELECT count(*) FROM pg_stat_activity WHERE usename='stock_service_app'") == "0", "idle DB connections were retained")
    with row_lock():
        rpc("start", key="one", method="POST", path="/reservations", body='{"units":1}', headers={"Content-Type":"application/json", "Authorization":"Bearer synthetic-never-log"})
        wait_for(lambda: waiting() == 1, "first write never entered DB")
        assert call("/live") == {"live": True}
        assert not rpc("done", key="one")["done"], "live waited for the blocked writer"
        rpc("start", key="two", method="POST", path="/reservations", body='{"units":1}', headers={"Content-Type":"application/json"})
        wait_for(lambda: waiting() == 2, "two independent worker DB sessions were not observed")
        assert sql("SELECT count(*) FROM pg_stat_activity WHERE usename='stock_service_app'") == "2"
    assert rpc("await", key="one")["status"] == 201
    assert rpc("await", key="two")["status"] == 201
    assert state() == "98|2|2"
    print("Two independent HTTP writes owned two real DB sessions; live responded while one waited.")
    sql("CREATE FUNCTION stock_reject_audit() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic rejection' USING ERRCODE='23514'; END $$; CREATE TRIGGER stock_reject_audit BEFORE INSERT ON stock_service_audit FOR EACH ROW EXECUTE FUNCTION stock_reject_audit()")
    result = call("/reservations", 409, "POST", '{"units":2}', {"Content-Type":"application/json"})
    assert result == {"error":"write_rejected_rolled_back"}
    assert state() == "98|2|2", "failed audit partially committed stock or reservation"
    sql("DROP TRIGGER stock_reject_audit ON stock_service_audit; DROP FUNCTION stock_reject_audit()")
    call("/reservations", 201, "POST", '{"units":2}', {"Content-Type":"application/json"})
    assert state() == "96|3|3"
    print("An actual failed audit write rolled back both earlier writes; a later request recovered.")
    wait_for(lambda: sql("SELECT count(*) FROM pg_stat_activity WHERE usename='stock_service_app'") == "0", "lease remained before outage")
    subprocess.run(["docker", "kill", "--signal=STOP", db], check=True, stdout=subprocess.DEVNULL)
    paused = True
    assert call("/live") == {"live":True}
    call("/ready", 503)
    call("/reservations", 503, "POST", '{"units":1}', {"Content-Type":"application/json"})
    subprocess.run(["docker", "kill", "--signal=CONT", db], check=True, stdout=subprocess.DEVNULL)
    paused = False
    wait_for(lambda: sql("SELECT 1") == "1", "database did not resume", 5)
    assert call("/ready") == {"ready":True}
    assert state() == "96|3|3", "unavailable begin unexpectedly wrote data"
    call("/reservations", 201, "POST", '{"units":1}', {"Content-Type":"application/json"})
    assert state() == "95|4|4"
    assert len(call("/reservations")) == 4
    sql("UPDATE stock_service_stock SET available=1 WHERE id=1")
    assert call("/reservations", 409, "POST", '{"units":2}', {"Content-Type":"application/json"}) == {"error":"stock_empty"}
    assert state() == "1|4|4"
    sql("UPDATE stock_service_stock SET available=95 WHERE id=1")
    print("Stopped postmaster: live stayed healthy, ready/write returned 503, then readiness/write recovered without replay.")
    with row_lock():
        rpc("start", key="drain", method="POST", path="/reservations", body='{"units":1}', pipeline=True)
        wait_for(lambda: waiting() == 1, "drain writer never entered DB")
        assert call("/stop", 200, "POST") == {"stopping":True}
        wait_for(lambda: rpc("closed")["closed"], "listener did not close during drain", 1)
        assert not rpc("done", key="drain")["done"], "write did not remain in flight until lock release"
    assert rpc("await", key="drain")["status"] == 201
    finished = rpc("finish")
    assert finished["exit"] == 0, finished
    output = finished["output"]
    assert "Stopped Shutdown" in output and "active=0 peak=2 contexts=2" in output, output
    assert "Logs dropped=0" in output
    records = [json.loads(line) for line in output.splitlines() if line.startswith("{")]
    assert sorted(r["request_id"] for r in records) == sorted(ids)
    assert len(set(ids)) == len(ids)
    assert {r["worker"] for r in records} == {0,1}
    assert any(r["outcome"] == "write_rejected_rolled_back" for r in records)
    for secret in ("synthetic-never-log", "synthetic rejection", "UPDATE public", "INSERT INTO"):
        assert secret not in output + finished["error"]
    assert state() == "94|5|5"
    wait_for(lambda: sql("SELECT count(*) FROM pg_stat_activity WHERE usename='stock_service_app'") == "0", "DB sockets survived context closure", 3)
    print(next(line for line in output.splitlines() if line.startswith("Stopped ")))
    print("Independent SQL final state: 94 available, 5 reservations, 5 audit rows; redacted correlated records=" + str(len(records)))
    print("Drain closed listener before active commit; response finished, pipeline stopped, contexts/sockets closed and redacted IDs correlated.")
    print("Stock service acceptance passed: disposable PostgreSQL + real loopback, bounded owned transaction leases.")
finally:
    if paused:
        subprocess.run(["docker", "kill", "--signal=CONT", db], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    agent.stdin.close()
    try:
        agent.wait(timeout=5)
    except subprocess.TimeoutExpired:
        agent.kill()
        agent.wait()
