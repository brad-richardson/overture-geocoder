"""Replay the address suites against a local V2 index, without using external services."""
import json
import sys
import urllib.parse
import urllib.request
from collections import Counter, defaultdict
from pathlib import Path


SUITES = ("address-eval", "written-address", "numbered-street-address", "missing-house-number")


def rank(suite, case, features):
    from scripts.benchmark_v2_forward import retained_candidates, score_case
    from scripts.proto_score_numbered import same_address
    from scripts.proto_score_written import right

    if suite in ("written-address", "numbered-street-address"):
        candidates = retained_candidates(case, features, limit=10)
        return next((i for i, item in enumerate(candidates, 1)
                     if (right(case, {"candidates": [item]}) if suite == "written-address"
                         else same_address(case, item))), None)
    # Do not count returning a street as finding a house or vice versa.
    return next((i for i, f in enumerate(features, 1)
                 if f["properties"]["feature_type"] == case["expected_feature_type"]
                 and score_case(case, [f], semantic_scoring=True)[0]), None)


def cases_for(suite):
    return json.loads(Path(f"benchmarks/{suite}-cases-v1.json").read_text())["cases"]


def target_id(case):
    if case["expected_feature_type"] == "address":
        return case.get("expected_gers_id") or case["id"].rsplit(":", 1)[-1]


def match_targets(db, source, output):
    """Check which frozen address targets still have a numbered street under the same ID."""
    ids = {target_id(case) for suite in SUITES for case in cases_for(suite)}
    ids.discard(None)
    db.execute("CREATE TEMP TABLE targets AS SELECT unnest(?) AS id", [sorted(ids)])
    found = db.execute("""
        SELECT id FROM read_parquet(?) SEMI JOIN targets USING (id)
        WHERE trim(street) <> '' AND trim(number) <> ''
    """, [str(source)]).fetchall()
    output.write_text(json.dumps(sorted(row[0] for row in found)))


def run(url, matched=None):
    for suite in SUITES:
        cases = cases_for(suite)
        groups = defaultdict(Counter)
        expensive = Counter()
        ranks = []
        reads = []
        for case in cases:
            params = dict(q=case["query"], limit=10, autocomplete="false")
            if case.get("proximity"):
                params["proximity"] = ",".join(map(str, case["proximity"]))
            params.update(case.get("request_params") or {})
            with urllib.request.urlopen(url + "/v2/forward?" + urllib.parse.urlencode(params),
                                        timeout=60) as response:
                data = json.load(response)
            ranks.append(rank(suite, case, data["features"]))
            storage = {key: value[0] for key, value in data["metadata"]["storage"].items()}
            reads.append(sum(storage.values()))
            if reads[-1] >= 100:
                expensive.update(storage)
            labels = [case["strata"]["country"]]
            if matched is not None and target_id(case):
                labels.append("retained" if target_id(case) in matched else "unmatched")
            for label in labels:
                groups[label].update(n=1, first=int(ranks[-1] == 1), high_reads=int(reads[-1] >= 100))
        for label, values in sorted(groups.items()):
            print("GROUP", suite, label, json.dumps(dict(values)))
        print("READS_100_PLUS", suite, json.dumps(dict(expensive)))
        reads.sort()
        print(f"CHECK {suite} n={len(ranks)} first={ranks.count(1)} in_ten={sum(map(bool, ranks))} "
              f"reads_p50={reads[len(reads)//2]} reads_p95={reads[int(len(reads)*0.95)]}", flush=True)


if __name__ == "__main__":
    run(sys.argv[1], set(json.loads(Path(sys.argv[2]).read_text())) if len(sys.argv) > 2 else None)
