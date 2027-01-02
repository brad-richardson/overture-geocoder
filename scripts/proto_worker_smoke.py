"""Check a local public-mode Wrangler Worker with an empty simulated bucket.

Run as in v2-worker-routes.yml. Both addresses must stay on loopback.
"""
from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import subprocess
import sys
import threading
import time

from proto_route_smoke import ask, wrong

WORKER = "http://127.0.0.1:8815"


class Upstream(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/id/stall":
            time.sleep(10)  # no headers
        elif self.path.startswith("/reverse?"):
            self.send_response(200)
            self.end_headers()
            time.sleep(10)  # headers, but no body
        else:
            self.send_response(404)
            self.end_headers()
            self.wfile.write(b"{}")


def check(path, expected, code):
    status, body, headers = ask(WORKER + path)
    assert status == expected, (path, status, expected)
    problem = wrong(status, body, headers, code)
    assert problem is None, (path, problem)


def main():
    with ThreadingHTTPServer(("127.0.0.1", 8816), Upstream) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        # A missing directory should give every cold waiter a JSON 503.
        # Cross-request locks in the hosted Worker previously produced 500s.
        with ThreadPoolExecutor(8) as pool:
            cold = [pool.submit(check, "/v2/autocomplete?q=New", 503, "storage_unavailable")
                    for _ in range(8)]
            for response in cold:
                response.result()
        subprocess.run([sys.executable, Path(__file__).with_name("proto_route_smoke.py"),
                        WORKER, "--no-index", "--public"], check=True)
        with ThreadPoolExecutor(2) as pool:
            started = time.monotonic()
            lookup = pool.submit(check, "/v2/id/stall", 502, "id_index_unavailable")
            check("/v2/reverse?lat=42&lon=-71&layer=division", 502, "division_unavailable")
            lookup.result()
            assert 4 < time.monotonic() - started < 9, "expected a five-second upstream timeout"
        server.shutdown()

    # Miniflare resets both buckets at the wall-clock minute. Leave time
    # for the entire burst, including the requests after the first 429.
    remaining = 60 - time.time() % 60
    if remaining < 15:
        time.sleep(remaining + 0.1)

    # Missing text consumes the typing allowance without reading R2.
    # Earlier smoke requests may have used part of this minute's quota.
    for attempt in range(241):
        status, _, _ = ask(WORKER + "/v2/autocomplete")
        if status == 429:
            break
        assert status == 400
    else:
        raise AssertionError("typing quota never reached")
    assert attempt >= 210, "unexpected typing allowance"
    for path in ("autocomplete?q=New", "search?q=New&autocomplete=true", "search?q=New&autocomplete=1",
                 "search?q=&autocomplete=true", "search?q=New&autocomplete=1&limit=11"):
        check("/v2/" + path, 429, "rate_limited")
    check("/v2/search?q=New&autocomplete=1&autocomplete=false", 400, "invalid_request")
    # These still reach full search. No index is available in this test.
    for suffix in ("", "&autocomplete=0", "&autocomplete=false"):
        check("/v2/search?q=New" + suffix, 503, "index_unavailable")
    for _ in range(61):
        status, _, _ = ask(WORKER + "/v2/search")
        if status == 429:
            break
        assert status == 400
    else:
        raise AssertionError("search quota never reached")
    for path in ("search?q=New", "reverse?lat=0&lon=0", "id/missing"):
        check("/v2/" + path, 429, "rate_limited")
    print("Public Worker cold loads, timeouts and separate quotas passed")


if __name__ == "__main__":
    main()
