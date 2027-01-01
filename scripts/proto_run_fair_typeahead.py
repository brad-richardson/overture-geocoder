"""Runs benchmarks/typeahead-fair-cases-v1.json against a prototype server and scores it.

Right: a country whose code is the one meant; a town (any division) with one of the town's names within 50 km;
a place with one of its names (in any language; for a record that is not a division also one containing or
contained in a name) within 5 km. Counted at rank 1
and within the first 5, as a typeahead list shows them.
Usage: proto_run_fair_typeahead.py <cases.json> <base-url> <out.json> [extra query params, e.g. completions=2] [pause seconds]
"""
import sys, json, time, math, unicodedata, re, collections, urllib.parse, urllib.request, urllib.error
cases = json.load(open(sys.argv[1], encoding="utf-8"))["cases"]; base = sys.argv[2]; out = sys.argv[3]
# FAIR_PART=tune or FAIR_PART=rest: the half of the set that order changes are tuned on (sha256(id) even), or the other.
import os, hashlib
if os.environ.get("FAIR_PART"):
    even = lambda case: int(hashlib.sha256(case["id"].encode()).hexdigest(), 16) % 2 == 0
    cases = [case for case in cases if even(case) == (os.environ["FAIR_PART"] == "tune")]
extra = dict(urllib.parse.parse_qsl(sys.argv[4])) if len(sys.argv) > 4 else {}
pause = float(sys.argv[5]) if len(sys.argv) > 5 else 0.0
def norm(text):
    text = text.replace("ß", "ss")
    text = "".join(ch for ch in unicodedata.normalize("NFKD", text) if not unicodedata.combining(ch)).lower()
    return re.sub(r"[\W_]+", " ", text).strip()
def km(a, b, c, d):
    x = math.radians(d - b) * math.cos(math.radians((a + c) / 2)); return 6371 * math.hypot(x, math.radians(c - a))
DIVISIONS = {"country", "dependency", "region", "macroregion", "county", "macrocounty", "localadmin", "locality", "borough", "macrohood", "neighborhood", "microhood"}
def right(case, feature):
    props = feature["properties"]; kind = props.get("feature_type"); lon, lat = feature["geometry"]["coordinates"]
    if case["group"] == "country": return kind == "country" and props.get("country") == case["country"]
    if km(case["lat"], case["lon"], lat, lon) > case["tolerance_km"]: return False
    name = norm(props.get("name") or ""); names = {norm(n) for n in case["names"]}
    if case["group"] == "town": return kind in DIVISIONS and name in names
    if kind in ("street", "address") or not name: return False
    # The town a landmark stands in is not the landmark ("Sydney" for the Sydney Opera House).
    return name in names or (kind not in DIVISIONS and any(len(n) >= 4 and (n in name or name in n) for n in names))
rows = []
for case in cases:
    params = {"q": case["query"], "limit": "10", "cache": "0", **extra}
    started = time.time()
    try:
        with urllib.request.urlopen(urllib.request.Request(base + "/v2/forward?" + urllib.parse.urlencode(params), headers={"User-Agent": "proto-eval"}), timeout=60) as response:
            body = json.load(response); headers = response.headers
        rank = next((i + 1 for i, f in enumerate(body["features"]) if right(case, f)), None)
        rows.append({"id": case["id"], "group": case["group"], "style": case["style"], "query": case["query"], "name": case["name"], "rank": rank,
                     "top": [(f["properties"].get("name"), f["properties"].get("feature_type"), f["properties"].get("country")) for f in body["features"][:3]],
                     "reads": int(headers.get("X-Storage-Reads") or 0), "ms": float(headers.get("X-Query-Ms") or 0), "client_ms": (time.time() - started) * 1000})
    except Exception as error:
        row = {"id": case["id"], "group": case["group"], "style": case["style"], "query": case["query"], "name": case["name"], "rank": None, "error": str(error)[:80]}
        # What kind of failure: the Worker's own (JSON, X-Unavailable) or the platform's ("error code: 1102").
        if isinstance(error, urllib.error.HTTPError):
            row.update(status=error.code, content_type=error.headers.get("Content-Type"), unavailable=error.headers.get("X-Unavailable"), body=error.read()[:200].decode("utf-8", "replace"))
        rows.append(row)
    time.sleep(pause)
json.dump(rows, open(out, "w"), ensure_ascii=False)
q = lambda xs, p: sorted(xs)[min(len(xs) - 1, int(len(xs) * p))] if xs else 0
def line(label, part):
    ok = [r for r in part if "error" not in r]
    print("%-22s %4d   first %4d (%3.0f%%)   in 5 %4d (%3.0f%%)   in 10 %4d   reads p50/p95 %4d/%4d   ms p50/p95 %5.0f/%5.0f   errors %d" % (
        label, len(part), sum(r["rank"] == 1 for r in part), 100 * sum(r["rank"] == 1 for r in part) / max(1, len(part)),
        sum(bool(r["rank"]) and r["rank"] <= 5 for r in part), 100 * sum(bool(r["rank"]) and r["rank"] <= 5 for r in part) / max(1, len(part)),
        sum(bool(r["rank"]) for r in part), q([r["reads"] for r in ok], .5), q([r["reads"] for r in ok], .95), q([r["ms"] for r in ok], .5), q([r["ms"] for r in ok], .95), len(part) - len(ok)))
line("all", rows)
for key in ("group", "style"):
    for value in dict.fromkeys(r[key] for r in rows): line(f"{key}: {value}", [r for r in rows if r[key] == value])
