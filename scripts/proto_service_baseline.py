"""Manual, serial first-pass and repeat measurements on public V2 fixtures."""

from http.client import HTTPException
from statistics import median
import re
import sys
import time
from urllib.parse import urlencode

from scripts.proto_monitor import check, fetch, valid_origin
from scripts.proto_regressions import CASES, Case, matches


# A successful address that cost more reads than either expensive miss.
CONTROL = Case("long_address", dict(q="Rua Jose Maria Ferreira de Castro 88, 5344050"),
               "address", "BR", "Ferreira de Castro", (-23.553806, -46.745998, 0.05), number="88")
# A later data release may resolve these. Report the actual empty count.
HARD = ("7. JULA 47 BAČKA TOPOLA-GRAD", "6178 SUNWOOD Place, Westerville")


def fixtures():
    for text in ("New", "New Y", "Amst", "Rotterd", "São Pau", "Cape Tow"):
        yield "autocomplete", "autocomplete", dict(q=text, limit=5), None
    for lat, lon in ((52.3765, 4.887), (38.8977, -77.0365), (-23.553806, -46.745998),
                     (25.0334, 121.565)):
        yield "reverse", "reverse", dict(lat=lat, lon=lon, layer="address", radius=0.5, limit=1), None
    for case in CASES:
        if case.suggest or case.advisory or case.layer == "empty":
            continue
        group = "address" if case.number else "search"
        yield group, "search", dict(case.params, limit=10), case
    for query in HARD:
        yield "hard", "search", dict(q=query, limit=10), None
    yield "control", "search", dict(CONTROL.params, limit=10), CONTROL


def validate(version, group, route, case, headers, body):
    reads = int(headers["X-Storage-Reads"])
    features = body["features"]
    mode = "suggest" if route == "autocomplete" else route
    if (headers["X-Data-Version"] != version or body["geocoding"]["data_version"] != version
            or body["type"] != "FeatureCollection" or not isinstance(features, list)
            or (route != "reverse" and body["geocoding"]["mode"] != mode) or reads < 0
            or (route == "autocomplete" and reads != 1)
            or (not features and group not in ("hard", "varied"))
            or (case and not matches(case, features[:1]))):
        raise ValueError("unexpected result")
    if features:
        layer = features[0]["properties"]["geocoding"]["layer"]
        if not layer or (route == "reverse" and layer != "address"):
            raise ValueError("unexpected layer")
    return reads, not features


ERRORS = (OSError, HTTPException, LookupError, ValueError, TypeError, AttributeError,
          OverflowError, RecursionError)


def run(origin, get=fetch):
    if not valid_origin(origin):
        print("invalid_origin")
        return 1
    origin = origin.rstrip("/")
    try:
        status, headers, body = get(origin + "/health")
        if status != 200:
            raise ValueError
        version, _ = check("health", headers, body)
    except ERRORS:
        print("health_failed")
        return 1

    failed = False
    sites = set()
    for phase in ("first", "repeat"):
        groups = {}
        for group, route, params, case in fixtures():
            samples = groups.setdefault(group, [])
            start = time.monotonic()
            status = 0
            try:
                status, headers, body = get(f"{origin}/v2/{route}?" + urlencode(params))
                elapsed = round((time.monotonic() - start) * 1000)
                if status != 200:
                    raise ValueError
                reads, empty = validate(version, group, route, case, headers, body)
                # Discard the request ID. Keep only the three-letter site.
                site = re.fullmatch(r"[a-fA-F0-9]+-([A-Z]{3})", headers.get("CF-Ray", ""))
                if site:
                    sites.add(site[1])
                samples.append((elapsed, reads, empty))
            except ERRORS:
                failed = True
                print(phase, group, "failed", f"status={status}", flush=True)
                if status == 429:
                    return 1

        for group, samples in groups.items():
            if samples:
                ms, reads, empty = zip(*samples)
                print(phase, group, f"ok={len(ms)}", f"empty={sum(empty)}",
                      f"median_ms={median(ms):g}", f"max_ms={max(ms)}",
                      f"logical_reads={sum(reads)}", flush=True)
    print("sites=" + (",".join(sorted(sites)) or "unknown"))
    return int(failed)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("usage: python3 -m scripts.proto_service_baseline ORIGIN")
    sys.exit(run(sys.argv[1]))
