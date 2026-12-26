#!/usr/bin/env python3
"""Check the generated contract against real requests to the same binary."""
import json
from pathlib import Path
import runpy
import subprocess
import sys

helpers = runpy.run_path(str(Path(__file__).with_name("test-http-serving.py")))


def unique(pairs):
    result = dict(pairs)
    assert len(result) == len(pairs), pairs
    return result


def check(binary):
    raw = subprocess.check_output([binary, "--openapi"], timeout=5)
    doc = json.loads(raw, object_pairs_hook=unique)
    assert doc["openapi"] == "3.1.0"
    assert doc["info"] == {"title": "Shipping", "version": "1.0"}
    assert set(doc["paths"]) == {"/quote", "/bulk"}
    cases = []
    for path, minimum in [("/quote", 1), ("/bulk", 5)]:
        op = doc["paths"][path]["get"]
        assert op["parameters"] == [
            {"name": "grams", "in": "query", "required": True,
             "schema": {"type": "integer", "minimum": 1, "maximum": 5000}},
            {"name": "copies", "in": "query", "required": False,
             "schema": {"type": "integer", "minimum": minimum, "maximum": 10,
                        "default": minimum}},
        ]
        assert set(op["responses"]) == {"200", "400", "422", "500"}
        schema = op["responses"]["200"]["content"]["application/json"]["schema"]
        assert schema == {
            "type": "object", "required": ["cents"], "additionalProperties": False,
            "properties": {"cents": {"type": "integer", "minimum": minimum * 200, "maximum": 7000}},
        }
        cases.append((path + "?grams=1", 200, b'{"cents":%d}' % (minimum * 200)))
    cases.extend([
        ("/quote", 422, b""),
        ("/quote?grams=1&copies=", 422, b""),
        ("/quote?grams=1&%67rams=2", 422, b""),
        ("/quote?grams=5001", 422, b""),
        ("/bulk?grams=1&copies=4", 422, b""),
        ("/quote?grams=1&extra=1", 422, b""),
        ("/quote?grams=4294967296", 422, b""),
        ("/quote?grams=%FF", 400, b""),
        ("/quote?grams=" + "1" * 1025, 400, b""),
        ("/quote?copies=10&grams=5000", 200, b'{"cents":7000}'),
    ])
    with helpers["service"](binary) as (process, address):
        with helpers["connect"](address) as (sock, reader):
            for i, (target, status, body) in enumerate(cases):
                last = i == len(cases) - 1
                sock.sendall(helpers["request"](b"GET", target.encode(), close=last))
                helpers["response"](reader, status, body, close=last,
                                    content_type=b"application/json" if status == 200 else None)
            assert reader.read(1) == b""
        helpers["stopped"](process, "")


if __name__ == "__main__":
    check(sys.argv[1])
