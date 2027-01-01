"""Fixed v1 check: correctness (top ids), latency, error rate. Usage: v1_check.py out.json [baseline.json]"""
import hashlib, json, sys, time, urllib.request, urllib.parse, statistics
BASE = "https://geocoder.bradr.dev"
FWD = ["Boston", "Stoneham MA", "Paris", "Paris, Texas", "London", "Tokyo", "São Paulo", "München", "Cairo", "Sydney",
       "New York", "Massachusetts", "California", "Germany", "Brasil", "Seattle", "Portland OR", "Springfield IL",
       "Cape Town", "Nairobi", "Mumbai", "Beijing", "Moskva", "Toronto", "Vancouver", "Mexico City", "Buenos Aires",
       "Reykjavik", "Auckland", "Lagos", "Zürich", "Wien", "King County", "Middlesex County MA", "Back Bay Boston",
       "Brooklyn", "Montmartre", "Shibuya", "Ontario", "Bavaria"]
REV = [(42.3601, -71.0589), (48.8566, 2.3522), (35.6762, 139.6503), (-33.8688, 151.2093), (51.5074, -0.1278),
       (-23.5505, -46.6333), (30.0444, 31.2357), (47.6062, -122.3321), (19.4326, -99.1332), (-1.2921, 36.8219)]
def get(path):
    t = time.time()
    try:
        with urllib.request.urlopen(urllib.request.Request(BASE + path, headers={"User-Agent": "v1-check"}), timeout=20) as r:
            return r.status, json.loads(r.read()), (time.time() - t) * 1000
    except urllib.error.HTTPError as e:
        return e.code, None, (time.time() - t) * 1000
    except Exception as e:
        return -1, None, (time.time() - t) * 1000
def ids(body):
    rows = body if isinstance(body, list) else (body.get("results") or body.get("features") or [])
    out = []
    for r in rows[:3]:
        p = r.get("properties", r)
        out.append(p.get("gers_id") or p.get("id") or r.get("id"))
    return out
res, lat, errs, first_id = {}, [], 0, None
st, health, _ = get("/health"); res["/health"] = [st, health]
for q in FWD:
    path = "/search?" + urllib.parse.urlencode({"q": q, "limit": 3})
    st, body, ms = get(path); lat.append(ms); errs += st != 200
    res[path] = [st, ids(body) if body is not None else None]
    if body is not None and first_id is None and ids(body): first_id = ids(body)[0]
    time.sleep(1.1)
for la, lo in REV:
    path = f"/reverse?lat={la}&lon={lo}"
    st, body, ms = get(path); lat.append(ms); errs += st != 200
    res[path] = [st, hashlib.sha1(json.dumps(body, sort_keys=True).encode()).hexdigest()[:12]]
    time.sleep(1.1)
for q in ["/search?q=Boston&limit=1", "/search?q=Paris&limit=1", "/search?q=Tokyo&limit=1"]:
    st, body, _ = get(q); gid = ids(body)[0] if body is not None and ids(body) else None; time.sleep(1.1)
    if gid:
        st, body, ms = get("/id/" + gid); lat.append(ms); errs += st != 200
        res["/id/" + gid] = [st, hashlib.sha1(json.dumps(body, sort_keys=True).encode()).hexdigest()[:12]]
        time.sleep(1.1)
lat.sort(); n = len(lat)
summary = {"requests": n, "errors": errs, "p50_ms": round(lat[n // 2]), "p95_ms": round(lat[int(n * .95)]), "max_ms": round(lat[-1]),
           "version": (health or {}).get("version"), "when": time.strftime("%Y-%m-%dT%H:%M:%S")}
json.dump({"summary": summary, "results": res}, open(sys.argv[1], "w"), indent=1, ensure_ascii=False)
print(json.dumps(summary))
if len(sys.argv) > 2:
    base = json.load(open(sys.argv[2]))["results"]
    diff = [k for k in base if k != "/health" and base[k] != res.get(k)]
    print("DIFFERENT from baseline:", len(diff), diff[:10])
