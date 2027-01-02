"""Scores a benchmark_v2_forward.py result of written-address-cases-v1.json.

This historical label-based score is the `rank` column in forward-report.json.
See proto_score_address.py for the separate structured `strict_rank` score.

Right at rank 1: the top answer is the expected record, or (for an address) an address within 50 m whose
name carries the same house number (a unit of the same building counts), or (UK) a street within 300 m.
Usage: proto_score_written.py <result.json> [<result-before.json>] [--misses]
"""
import json, sys, re, hashlib, collections
held = lambda cid: int(hashlib.sha256(cid.encode()).hexdigest(), 16) % 10 < 3
norm = lambda text: re.sub(r"[^0-9a-z]", "", text.lower())
def right(case, row):
    top = (row["candidates"] or [None])[0]
    if not top: return False
    if top.get("id") == case["expected_gers_id"]: return True
    distance = top.get("distance_km")
    if distance is None: return False
    if case["expected_feature_type"] == "street": return top.get("feature_type") == "street" and distance <= 0.3
    number = norm(case["house_number"])
    return top.get("feature_type") == "address" and distance <= 0.05 and number in [norm(t) for t in re.split(r"\s+", top.get("name") or "")]
def load(path):
    data = json.load(open(path)); return {r["case_id"]: r for r in data["results"]}


if __name__ == "__main__":
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    cases = {c["id"]: c for c in json.load(open(__file__.rsplit("/", 2)[0] + "/benchmarks/written-address-cases-v1.json"))["cases"]}
    runs = [load(p) for p in args]
    countries = ["DE", "FR", "GB", "ES", "IT", "NL", "BR", "MX", "JP", "AU"]
    for run in runs:
        ok = {cid: right(cases[cid], row) for cid, row in run.items()}
        print("all %d/%d   looked-at %d/%d   held-out %d/%d" % (sum(ok.values()), len(ok), sum(v for c, v in ok.items() if not held(c)), sum(1 for c in ok if not held(c)),
                                                              sum(v for c, v in ok.items() if held(c)), sum(1 for c in ok if held(c))))
        table = collections.defaultdict(lambda: collections.defaultdict(lambda: [0, 0]))
        for cid, good in ok.items():
            cell = table[cases[cid]["query_style"]][cases[cid]["strata"]["country"]]; cell[1] += 1; cell[0] += (not good)
        print("failures / cases, all cases   %-30s" % "" + " ".join("%5s" % c for c in countries) + "   all")
        for kind in sorted(table, key=lambda k: -sum(v[0] for v in table[k].values())):
            cells = " ".join("%5s" % ("%d/%d" % tuple(table[kind][c]) if c in table[kind] else ".") for c in countries)
            print("  %-56s %s   %d/%d" % (kind, cells, sum(v[0] for v in table[kind].values()), sum(v[1] for v in table[kind].values())))
        print("  %-56s %s" % ("by country", " ".join("%5s" % ("%d/%d" % (sum(table[k][c][0] for k in table if c in table[k]), sum(table[k][c][1] for k in table if c in table[k]))) for c in countries)))
        if "--misses" in sys.argv:
            for cid, good in ok.items():
                if not good and not held(cid):
                    top = (run[cid]["candidates"] or [{}])[0]
                    print("   MISS", cases[cid]["query_style"], "|", cases[cid]["query"], "| stored:", cases[cid]["strata"]["stored"], "| got:", top.get("name"), top.get("feature_type"), top.get("distance_km"))
    if len(runs) == 2:
        a, b = ({cid: right(cases[cid], row) for cid, row in run.items()} for run in runs)
        print("second vs first: lost looked-at", [cases[c]["query"] for c in a if a[c] and not b[c] and not held(c)], "lost held-out", sum(1 for c in a if a[c] and not b[c] and held(c)), "gained", sum(1 for c in a if not a[c] and b[c]))
