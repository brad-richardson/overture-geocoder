"""Replay the address suites against a local V2 index, without using external services."""
import json
import sys
import urllib.parse
import urllib.request
from pathlib import Path

from scripts.benchmark_v2_forward import retained_candidates, score_case
from scripts.proto_score_numbered import same_address
from scripts.proto_score_written import right

SUITES = ("address-eval", "written-address", "numbered-street-address", "missing-house-number")


def rank(suite, case, features):
    if suite in ("written-address", "numbered-street-address"):
        candidates = retained_candidates(case, features, limit=10)
        return next((i for i, item in enumerate(candidates, 1)
                     if (right(case, {"candidates": [item]}) if suite == "written-address"
                         else same_address(case, item))), None)
    # Do not count returning a street as finding a house or vice versa.
    return next((i for i, f in enumerate(features, 1)
                 if f["properties"]["feature_type"] == case["expected_feature_type"]
                 and score_case(case, [f], semantic_scoring=True)[0]), None)


def run(url):
    for suite in SUITES:
        cases = json.loads(Path(f"benchmarks/{suite}-cases-v1.json").read_text())["cases"]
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
            reads.append(sum(item[0] for item in data["metadata"]["storage"].values()))
        reads.sort()
        print(f"CHECK {suite} n={len(ranks)} first={ranks.count(1)} in_ten={sum(map(bool, ranks))} "
              f"reads_p50={reads[len(reads)//2]} reads_p95={reads[int(len(reads)*0.95)]}", flush=True)


if __name__ == "__main__":
    run(sys.argv[1])
