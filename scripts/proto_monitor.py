"""Probe V2 with fixed public examples, printing only route labels and counters."""

import json
import math
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from http.client import HTTPException

PROBES = {
    "health": "/health",
    "autocomplete": "/v2/autocomplete?q=Rotterd&types=locality&limit=1",
    "search": "/v2/search?q=Keizersgracht+109+Amsterdam&layer=address&limit=1",
    "reverse": "/v2/reverse?lat=52.3765&lon=4.887&layer=address&radius=0.5&limit=1",
}
MAX_BYTES = 128 * 1024


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


def fetch(url):
    request = urllib.request.Request(url, headers={"User-Agent": "overture-geocoder-v2-monitor/1.0"})
    try:
        with urllib.request.build_opener(NoRedirect()).open(request, timeout=25) as response:
            data = response.read(MAX_BYTES + 1)
            if len(data) > MAX_BYTES:
                raise ValueError("oversize response")
            return response.status, response.headers, json.loads(data)
    except urllib.error.HTTPError as error:
        error.close()
        return error.code, {}, None


def check(label, headers, body):
    """Return version and logical reads after checking a successful response."""
    if label == "health":
        version = body["index"]
        if body["status"] != "ok" or not isinstance(version, str) or not version.rstrip("/"):
            raise ValueError("unhealthy")
        return version.rstrip("/"), None

    version = headers["X-Data-Version"]
    reads = int(headers["X-Storage-Reads"])
    meta = body["geocoding"]
    if not version or meta["data_version"] != version or reads < 0:
        raise ValueError("inconsistent metadata")
    if body["type"] != "FeatureCollection" or len(body["features"]) != 1:
        raise ValueError("expected one result")
    hit = body["features"][0]["properties"]["geocoding"]
    if hit["country_code"] != "NL":
        raise ValueError("wrong country")
    if label == "autocomplete":
        valid = (
            meta["mode"] == "suggest"
            and reads == 1
            and hit["layer"] == "division"
            and hit["name"].casefold() == "rotterdam"
        )
    elif label == "search":
        valid = (
            meta["mode"] == "search"
            and hit["layer"] == "address"
            and hit["street"].casefold() == "keizersgracht"
            and hit["housenumber"] == "109"
        )
    else:
        distance = hit["distance"]
        valid = (
            hit["layer"] == "address"
            and hit["city"].casefold() == "amsterdam"
            and type(distance) in (float, int)
            and math.isfinite(distance)
            and 0 <= distance <= 0.1
        )
    if not valid:
        raise ValueError("unexpected result")
    return version, reads


def valid_origin(origin):
    try:
        url = urllib.parse.urlsplit(origin)
        local = url.scheme == "http" and url.hostname in ("localhost", "127.0.0.1", "::1")
        return (
            bool(url.hostname)
            and (url.scheme == "https" or local)
            and url.username is None
            and url.port != 0
            and url.path in ("", "/")
            and "?" not in origin
            and "#" not in origin
            and not any(c.isspace() for c in origin)
        )
    except ValueError:
        return False


def run(origin, get=fetch):
    if not valid_origin(origin):
        print("invalid_origin")
        return 1
    versions = set()
    failed = False
    for label, path in PROBES.items():
        start = time.monotonic()
        status = 0
        reads = None
        try:
            status, headers, body = get(origin.rstrip("/") + path)
            if status == 200:
                version, reads = check(label, headers, body)
                versions.add(version)
                result = "ok"
            else:
                result = "http_error"
        except (OSError, HTTPException):
            result = "transport_error"
        except (KeyError, ValueError, TypeError, AttributeError, IndexError, OverflowError, RecursionError):
            result = "invalid_response"
        # Exception text, response fields and headers can include a URL or a
        # query. Keep the Actions log to a fixed vocabulary and numbers.
        elapsed = round((time.monotonic() - start) * 1000)
        print(f"{label} {result} status={status} elapsed_ms={elapsed} logical_reads={reads}", flush=True)
        failed |= result != "ok"
    if len(versions) > 1:
        print("generation_mismatch")
        failed = True
    return int(failed)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("usage: python3 scripts/proto_monitor.py ORIGIN")
    sys.exit(run(sys.argv[1]))
