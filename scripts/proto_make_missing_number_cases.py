"""Builds benchmarks/missing-house-number-cases-v1.json: a real street in a real town with a house number the street does not have.

The right answer is the street, in that town, as a street (not an address, not nothing).
Scored by name and distance: the answer's point within the spread of the street's own addresses.
"""
from pathlib import Path
import json, random, mmap, collections, hashlib, math
P = "/mnt/share/overture-local/proto/"
OUT = Path(__file__).resolve().parents[1] / "benchmarks/missing-house-number-cases-v1.json"
random.seed(2026122201)
# country: (cases, house number after the street)
COUNTRIES = {"US": (20, False), "BR": (10, True), "FR": (10, False), "DE": (10, True), "IT": (10, True), "ES": (10, True),
             "AU": (8, False), "MX": (8, True), "CA": (8, False), "NL": (6, True)}
pool = collections.defaultdict(list); seen = collections.Counter()
with open(P + "address-streets.stamped.tsv", encoding="utf-8") as f:
    for line in f:
        p = line.rstrip("\n").split("\t")
        if len(p) < 13 or p[6] not in COUNTRIES or not p[4].strip() or not p[1].strip(): continue
        seen[p[6]] += 1
        # reservoir of 400 per country
        k = seen[p[6]]
        if len(pool[p[6]]) < 400: pool[p[6]].append(p)
        else:
            j = random.randrange(k)
            if j < 400: pool[p[6]][j] = p
nb = open(P + "index-v8-2026-12-16.0/numbers.bin", "rb"); mm = mmap.mmap(nb.fileno(), 0, access=mmap.ACCESS_READ)
def rows(ptr):
    _, o, l = ptr.split(":"); raw = mm[int(o, 16):int(o, 16) + int(l, 16)]; at = 0; out = []
    while at < len(raw):
        ln = raw[at]; number = raw[at + 1:at + 1 + ln].decode("utf-8", "replace"); at += 1 + ln
        ln = raw[at]; at += 1 + ln
        lon = int.from_bytes(raw[at:at + 4], "little", signed=True) / 1e7; lat = int.from_bytes(raw[at + 4:at + 8], "little", signed=True) / 1e7
        at += 24; out.append((number, lat, lon))
    return out
def km(a, b, c, d):
    x = math.radians(d - b) * math.cos(math.radians((a + c) / 2)); y = math.radians(c - a); return 6371 * math.hypot(x, y)
cases = [{"id": "missing-number:reported:miami", "kind": "place", "query_style": "number_first", "query": "98765 SW 102ND ST MIAMI FL",
          "expected_name": "SW 102ND ST", "expected_feature_type": "street", "expected_lat": 25.6735849, "expected_lon": -80.3858077,
          "tolerance_km": 3.0, "strata": {"country": "US", "town": "Miami"}}]
for country, (count, after) in COUNTRIES.items():
    streets = pool[country]; random.shuffle(streets); made = 0
    for p in streets:
        if made >= count - (country == "US"): break
        rs = rows(p[0]); plain = [int(r[0]) for r in rs if r[0].isdigit()]
        if len(plain) < 5 or len(p[1]) < 4: continue
        lat, lon = float(p[8]), float(p[9])
        spread = max(km(lat, lon, r[1], r[2]) for r in rs)
        if spread > 5: continue
        # a number past the end of the street, as a mistyped or out-of-date one would be
        number = max(plain) + random.choice([10, 37, 120, 400, 1500])
        town = p[4].title() if p[4].isupper() else p[4]
        street = p[1].title() if p[1].isupper() and random.random() < 0.5 else p[1]
        state = p[5].split("-")[1] if "-" in p[5] else ""
        first = f"{street} {number}" if after else f"{number} {street}"
        tails = [f", {town}", f" {town}"] + ([f", {town}, {state}", f" {town} {state}"] if country in ("US", "CA", "AU") and state else [])
        made += 1
        cases.append({"id": f"missing-number:{country}:{hashlib.sha256((p[1] + '|' + p[4] + '|' + p[5]).encode()).hexdigest()[:16]}",
                      "kind": "place", "query_style": "number_last" if after else "number_first", "query": first + random.choice(tails),
                      "expected_name": p[1], "expected_feature_type": "street", "expected_lat": lat, "expected_lon": lon,
                      "tolerance_km": round(max(0.5, spread + 0.3), 2), "strata": {"country": country, "town": town}})
json.dump({"schema": "benchmark-v2-forward-cases-v1",
           "description": "A real street in a real town with a house number past the end of the street, 10 countries. The right answer is that street, as a street. Name-and-distance scored against the street's address record; the tolerance is the spread of its addresses. Held-out part: sha256(id) % 10 < 3.",
           "cases": cases}, open(OUT, "w"), ensure_ascii=False, indent=1)
held = lambda cid: int(hashlib.sha256(cid.encode()).hexdigest(), 16) % 10 < 3
print(len(cases), "cases; held out", sum(held(c["id"]) for c in cases))
for c in random.sample(cases, 14): print("  ", c["query"], " =>", c["expected_name"], c["tolerance_km"])
