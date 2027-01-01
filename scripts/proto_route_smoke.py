#!/usr/bin/env python3
"""PROTOTYPE: ask every v2 route of a server and check the status and the
shape of each answer, so that a route which exists in the code cannot be a
404 at the door (as /v2/reverse and /v2/id/ once were in the Worker).

Works against the local server and against the Worker (run locally with
`wrangler dev`, or deployed). `--no-index`: the server has no index to read
(a Worker run locally with an empty bucket); a route that needs the index
may then answer 503, but never 404, and what is checked before the index
is read (parameters, unknown paths, methods) must answer as always.

Unless --id-disabled is set, asks v1's public id route once (for an id nobody has), through the server.

Usage: python scripts/proto_route_smoke.py http://127.0.0.1:8790 [--no-index] [--id-disabled]
"""
from __future__ import annotations

import json
import sys
import urllib.error
import urllib.request

NOBODY = "00000000-0000-0000-0000-000000000000"
# path, statuses allowed with an index, check of the body ("collection",
# "contract": a collection with the contract's block, or an error code),
# whether it is decided before the index is read
CASES = [
    ("/health", {200}, None, True),
    ("/v2/forward?q=amsterdam", {200}, "collection", False),
    ("/v2/forward", {400}, "invalid_request", False),
    ("/v2/search?q=amsterdam", {200}, "contract", False),
    ("/v2/search?q=amsterdam&limit=1&debug=1", {200}, "contract", False),
    ("/v2/search?q=Amsterdam&types=locality&bbox=4,51,6,53", {200}, "contract", False),
    ("/v2/search?q=Main&layer=street&bbox=4,51,6,53", {200}, "contract", False),
    ("/v2/search?q=Main&bbox=1,1,1,2", {400}, "invalid_request", False),
    ("/v2/search?q=Main&countrycode=NZ", {400}, "invalid_request", True),
    ("/v2/search?q=Main&lat=10", {400}, "invalid_request", False),
    ("/v2/search?q=Main&proximity=bad", {400}, "invalid_request", False),
    ("/v2/search", {400}, "invalid_request", False),
    ("/v2/reverse?lat=52.37&lon=4.89", {200}, "contract", False),
    ("/v2/reverse?lat=52.37&lon=4.89&limit=3&radius=0.5&layer=address,poi", {200}, "contract", False),
    ("/v2/reverse?lat=52.37&lon=4.89&layer=address&bbox=4,51,6,53", {200}, "contract", False),
    ("/v2/reverse?lat=52.37&lon=4.89&layer=division&radius=1", {400}, "invalid_request", True),
    ("/v2/reverse?lat=0&lon=0", {200}, "contract", False),
    ("/v2/reverse?lon=4.89", {400}, "invalid_request", True),
    ("/v2/reverse?lat=95&lon=4.89", {400}, "invalid_request", True),
    ("/v2/reverse?lat=52.37&lon=4.89&layer=nonsense", {400}, "invalid_request", True),
    ("/v2/reverse?lat=52.37&lon=4.89&limit=0", {400}, "invalid_request", True),
    ("/v2/reverse?lat=52.37&lon=4.89&radius=5", {400}, "invalid_request", True),
    ("/v2/id/not%20an%20id", {400}, "invalid_request", True),
    (f"/v2/id/{NOBODY}", {404}, "not_found", True),
    ("/v2/nothing", {404}, None, True),
    ("/v2/reverse/", {404}, None, True),
    ("/v2/id", {404}, None, True),
    ("/v3/search?q=amsterdam", {404}, None, True),
]


def ask(url: str, method: str = "GET") -> tuple[int, bytes]:
    request = urllib.request.Request(url, method=method, headers={"User-Agent": "proto-route-smoke"})
    try:
        with urllib.request.urlopen(request, timeout=90) as response:
            return response.status, response.read()
    except urllib.error.HTTPError as error:
        return error.code, error.read()


def wrong(body: bytes, check: str | None) -> str | None:
    if check is None:
        return None
    try:
        parsed = json.loads(body)
    except ValueError:
        return "the body is not JSON"
    if check in ("collection", "contract"):
        if parsed.get("type") != "FeatureCollection" or not isinstance(parsed.get("features"), list):
            return "not a FeatureCollection"
        if check == "contract":
            block = parsed.get("geocoding")
            if not isinstance(block, dict) or "version" not in block or "query" not in block:
                return "no geocoding block with version and query"
            for feature in parsed["features"]:
                inner = feature.get("properties", {}).get("geocoding")
                if not isinstance(inner, dict) or "type" not in inner or "label" not in inner:
                    return "a feature without properties.geocoding.type and label"
        return None
    return None if parsed.get("error") == check else f"error is {parsed.get('error')!r}, not {check!r}"


def main() -> int:
    base = sys.argv[1].rstrip("/")
    no_index = "--no-index" in sys.argv[2:]
    failed = 0
    for path, statuses, check, before_index in CASES:
        if "--id-disabled" in sys.argv[2:] and path == f"/v2/id/{NOBODY}":
            statuses, check = {501}, "id_index_disabled"
        status, body = ask(base + path)
        allowed = set(statuses)
        if no_index and not before_index:
            allowed.add(503)
        problem = None
        if status not in allowed:
            problem = f"status {status}, expected {sorted(allowed)}"
        elif status in statuses:
            problem = wrong(body, check)
        print(f"{'FAIL' if problem else 'ok  '} {status} {path}" + (f": {problem}" if problem else ""))
        failed += problem is not None
    status, _ = ask(base + "/v2/reverse?lat=52.37&lon=4.89", method="POST")
    problem = None if status == 405 else f"status {status}, expected 405"
    print(f"{'FAIL' if problem else 'ok  '} {status} POST /v2/reverse" + (f": {problem}" if problem else ""))
    failed += problem is not None
    print(f"{len(CASES) + 1 - failed} of {len(CASES) + 1} right")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
